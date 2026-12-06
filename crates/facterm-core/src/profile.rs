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
    /// Port forwards (tunnels) attached to this session.
    pub forwards: Vec<PortForward>,
    /// Forward the local SSH agent to the server (`ForwardAgent`).
    pub agent_forwarding: bool,
    /// Ask for zlib compression (`Compression yes`).
    pub compression: bool,
    /// Unanswered keepalives before the connection is dropped
    /// (`ServerAliveCountMax`); 0 means the default (3).
    pub keepalive_count_max: u32,
}

/// Which way a port forward carries connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ForwardKind {
    /// `-L`: a local port reaches `dest` through the server.
    #[default]
    Local,
    /// `-R`: a port on the server reaches `dest` through this computer.
    Remote,
    /// `-D`: a local SOCKS4/SOCKS5 proxy whose connections leave from the server.
    Dynamic,
}

/// One SSH port forward. Addresses are never resolved when saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PortForward {
    pub kind: ForwardKind,
    /// Address the listening side binds (local for Local/Dynamic, the
    /// server for Remote). Empty means loopback.
    pub bind_address: String,
    pub bind_port: u16,
    /// Destination (unused for Dynamic).
    pub dest_host: String,
    pub dest_port: u16,
    /// Start with the session's tunnel set.
    pub auto_start: bool,
    pub label: String,
}

impl Default for PortForward {
    fn default() -> Self {
        Self {
            kind: ForwardKind::Local,
            bind_address: String::new(),
            bind_port: 0,
            dest_host: String::new(),
            dest_port: 0,
            auto_start: true,
            label: String::new(),
        }
    }
}

impl PortForward {
    /// OpenSSH-style spec, e.g. `L 8080:intranet:80` or `D 1080`.
    pub fn spec(&self) -> String {
        let bind = if self.bind_address.is_empty() {
            self.bind_port.to_string()
        } else if self.bind_address.contains(':') {
            format!("[{}]:{}", self.bind_address, self.bind_port)
        } else {
            format!("{}:{}", self.bind_address, self.bind_port)
        };
        match self.kind {
            ForwardKind::Local => format!("L {bind} → {}:{}", self.dest_host, self.dest_port),
            ForwardKind::Remote => format!("R {bind} → {}:{}", self.dest_host, self.dest_port),
            ForwardKind::Dynamic => format!("D {bind} (SOCKS)"),
        }
    }

    /// Problems that stop the forward from starting, empty when valid.
    pub fn validate(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.bind_port == 0 && self.kind != ForwardKind::Remote {
            out.push("The listening port is missing.".to_string());
        }
        if self.kind != ForwardKind::Dynamic {
            if self.dest_host.trim().is_empty() {
                out.push("The destination host is missing.".to_string());
            }
            if self.dest_port == 0 {
                out.push("The destination port is missing.".to_string());
            }
        }
        out
    }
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
            forwards: Vec::new(),
            agent_forwarding: false,
            compression: false,
            keepalive_count_max: 0,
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

/// Remote Desktop (RDP) settings. The password lives in the secret store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RdpProfile {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub domain: String,
    /// `None`: fit the window / client default.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fullscreen: bool,
    /// 15, 16, 24 or 32; `None` for the client default.
    pub color_depth: Option<u8>,
    /// Remote Desktop Gateway host, if any.
    pub gateway: String,
    /// Connect to the console / admin session.
    pub admin: bool,
    pub clipboard: bool,
    pub drives: bool,
    pub audio: bool,
    /// Accept a certificate that does not verify (client-dependent).
    pub ignore_certificate: bool,
}

impl Default for RdpProfile {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 3389,
            username: String::new(),
            domain: String::new(),
            width: None,
            height: None,
            fullscreen: false,
            color_depth: None,
            gateway: String::new(),
            admin: false,
            clipboard: true,
            drives: false,
            audio: false,
            ignore_certificate: false,
        }
    }
}

/// VNC (RFB) settings. The password lives in the secret store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VncProfile {
    pub host: String,
    pub port: u16,
    /// Only some servers (Apple Remote Desktop, VeNCrypt) use a user name.
    pub username: String,
    /// Send no keyboard or mouse input.
    pub view_only: bool,
    /// Ask the server to keep other viewers connected.
    pub shared: bool,
    /// Reach the server through this saved SSH session (a local forward).
    pub ssh_tunnel: Option<String>,
}

impl Default for VncProfile {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 5900,
            username: String::new(),
            view_only: false,
            shared: true,
            ssh_tunnel: None,
        }
    }
}

/// A web page (router admin UI, IPMI…), opened in the system browser.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WebProfile {
    pub url: String,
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
    Rdp(RdpProfile),
    Vnc(VncProfile),
    Web(WebProfile),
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
    /// Free-form description (imported comments land here).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Pinned in Favorites.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    /// Where an imported profile came from, e.g. `remmina:/path/x.remmina`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

impl Default for SessionProfile {
    /// An unnamed local-shell profile; set `id`, `name` and `kind`.
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            folder: String::new(),
            color: None,
            kind: SessionKind::Local { shell: None },
            notes: String::new(),
            favorite: false,
            origin: None,
        }
    }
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
            notes: String::new(),
            favorite: false,
            origin: None,
        }
    }

    /// Short type label shown on tabs and pane headers.
    pub fn type_label(&self) -> &'static str {
        match self.kind {
            SessionKind::Local { .. } => "LOCAL",
            SessionKind::Ssh(_) => "SSH",
            SessionKind::Telnet(_) => "TELNET",
            SessionKind::Serial(_) => "SERIAL",
            SessionKind::Rdp(_) => "RDP",
            SessionKind::Vnc(_) => "VNC",
            SessionKind::Web(_) => "WEB",
            SessionKind::Sim { .. } => "SIM",
            SessionKind::Unsupported { .. } => "N/A",
        }
    }

    /// Host (or URL) and port a profile connects to, for display and
    /// duplicate detection. Serial, local and sim sessions have none.
    pub fn endpoint(&self) -> Option<(String, u16)> {
        match &self.kind {
            SessionKind::Ssh(s) => Some((s.host.clone(), s.port)),
            SessionKind::Telnet(t) => Some((t.host.clone(), t.port)),
            SessionKind::Rdp(r) => Some((r.host.clone(), r.port)),
            SessionKind::Vnc(v) => Some((v.host.clone(), v.port)),
            SessionKind::Web(w) => Some((w.url.clone(), 0)),
            SessionKind::Unsupported { host, port, .. } => Some((host.clone(), *port)),
            SessionKind::Local { .. } | SessionKind::Serial(_) | SessionKind::Sim { .. } => None,
        }
    }

    /// Whether the session opens a terminal pane (not RDP, VNC or web).
    pub fn is_terminal(&self) -> bool {
        !matches!(
            self.kind,
            SessionKind::Rdp(_)
                | SessionKind::Vnc(_)
                | SessionKind::Web(_)
                | SessionKind::Unsupported { .. }
        )
    }

    pub fn ssh(&self) -> Option<&SshProfile> {
        match &self.kind {
            SessionKind::Ssh(s) => Some(s),
            _ => None,
        }
    }
}
