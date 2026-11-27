//! Saved session profiles.

use serde::{Deserialize, Serialize};

/// Sidebar colour tags (baseline spec §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagColor {
    Red,
    Amber,
    Green,
    Blue,
    Violet,
    Gray,
}

impl TagColor {
    pub const ALL: [TagColor; 6] = [
        TagColor::Red,
        TagColor::Amber,
        TagColor::Green,
        TagColor::Blue,
        TagColor::Violet,
        TagColor::Gray,
    ];

    pub fn rgb(self) -> [u8; 3] {
        match self {
            TagColor::Red => [0xc0, 0x50, 0x4d],
            TagColor::Amber => [0xc3, 0x8a, 0x2e],
            TagColor::Green => [0x4f, 0x9a, 0x6a],
            TagColor::Blue => [0x4a, 0x8f, 0xd6],
            TagColor::Violet => [0x8a, 0x74, 0xc9],
            TagColor::Gray => [0x7b, 0x82, 0x8c],
        }
    }
}

/// What kind of session a profile opens, with its type-specific settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SessionKind {
    Local {
        /// Program to run; `None` means the platform default shell.
        #[serde(default)]
        shell: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionProfile {
    pub id: String,
    pub name: String,
    /// Slash-separated folder path; empty means the root.
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub color: Option<TagColor>,
    pub kind: SessionKind,
}

impl SessionProfile {
    pub const LOCAL_ID: &'static str = "local";

    /// The ad-hoc local shell profile.
    pub fn local_default() -> Self {
        Self {
            id: Self::LOCAL_ID.to_string(),
            name: "Local terminal".to_string(),
            folder: String::new(),
            color: None,
            kind: SessionKind::Local { shell: None },
        }
    }

    /// Short type label shown on tabs and pane headers.
    pub fn type_label(&self) -> &'static str {
        match self.kind {
            SessionKind::Local { .. } => "LOCAL",
        }
    }
}
