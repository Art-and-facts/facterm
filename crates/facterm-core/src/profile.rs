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

/// How an SSH session authenticates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SshAuth {
    #[default]
    Password,
    Key,
    Agent,
}

/// SSH session settings. Secrets (password, passphrase) live in the secret store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshProfile {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: SshAuth,
    pub key_path: Option<String>,
    /// Saved SSH profile ids to hop through, in order.
    pub jumps: Vec<String>,
    pub keepalive_secs: u32,
    pub legacy_algorithms: bool,
    /// Reach the (first) host through this proxy.
    pub proxy: Option<ProxyConfig>,
}

impl Default for SshProfile {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 22,
            username: String::new(),
            auth: SshAuth::Password,
            key_path: None,
            jumps: Vec::new(),
            keepalive_secs: 15,
            legacy_algorithms: false,
            proxy: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyKind {
    Socks4,
    #[default]
    Socks5,
    Http,
    /// A local command whose stdin/stdout carry the connection.
    Command,
}

/// A proxy for SSH and Telnet. Its password is in the secret store.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyConfig {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub username: String,
    /// For `Command`: `%host`, `%port` and `%user` are substituted.
    pub command: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Newline {
    /// Enter sends CR LF.
    #[default]
    CrLf,
    /// Enter sends CR NUL.
    CrNul,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelnetProfile {
    pub host: String,
    pub port: u16,
    pub newline: Newline,
    /// IAC NOP interval; 0 turns it off.
    pub keepalive_secs: u32,
    pub proxy: Option<ProxyConfig>,
}

impl Default for TelnetProfile {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 23,
            newline: Newline::CrLf,
            keepalive_secs: 60,
            proxy: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Parity {
    #[default]
    None,
    Odd,
    Even,
    Mark,
    Space,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flow {
    #[default]
    None,
    XonXoff,
    RtsCts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerialProfile {
    /// `None`: ask for the port each time the session connects.
    pub port: Option<String>,
    pub baud: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: Parity,
    pub flow: Flow,
}

impl Default for SerialProfile {
    fn default() -> Self {
        Self {
            port: None,
            baud: 9600,
            data_bits: 8,
            stop_bits: 1,
            parity: Parity::None,
            flow: Flow::None,
        }
    }
}

impl SerialProfile {
    /// e.g. `115200 8N1`.
    pub fn summary(&self) -> String {
        let p = match self.parity {
            Parity::None => 'N',
            Parity::Odd => 'O',
            Parity::Even => 'E',
            Parity::Mark => 'M',
            Parity::Space => 'S',
        };
        format!("{} {}{p}{}", self.baud, self.data_bits, self.stop_bits)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SimFlavor {
    #[default]
    Linux,
    Cisco,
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
    Ssh(SshProfile),
    Telnet(TelnetProfile),
    Serial(SerialProfile),
    /// A session type facterm cannot open (imported from MobaXterm: RDP,
    /// VNC, FTP…). Kept so nothing is lost.
    Unsupported {
        #[serde(default)]
        kind_name: String,
        #[serde(default)]
        host: String,
        #[serde(default)]
        port: u16,
        #[serde(default)]
        username: String,
    },
    /// Simulated device: a Linux box or a Cisco IOS switch inside facterm.
    Sim {
        #[serde(default)]
        flavor: SimFlavor,
        #[serde(default)]
        host: String,
        #[serde(default)]
        username: String,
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
            SessionKind::Ssh(_) => "SSH",
            SessionKind::Telnet(_) => "TELNET",
            SessionKind::Serial(_) => "SERIAL",
            SessionKind::Sim { .. } => "SIM",
            SessionKind::Unsupported { .. } => "N/A",
        }
    }

    pub fn ssh(&self) -> Option<&SshProfile> {
        match &self.kind {
            SessionKind::Ssh(s) => Some(s),
            _ => None,
        }
    }
}
