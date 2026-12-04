//! Create / edit a saved session (baseline §9.9, plus jump hosts, keepalive
//! and legacy algorithms).

use crate::library::SecretEdit;
use crate::theme::Tokens;
use facterm_core::library::{Library, normalize_folder};
use facterm_core::profile::{
    Flow, ForwardKind, Newline, Parity, PortForward, ProxyConfig, ProxyKind, RdpProfile,
    SerialProfile, SessionKind, SessionProfile, SimFlavor, SshAuth, SshProfile, TagColor,
    TelnetProfile, VncProfile, WebProfile,
};
use facterm_core::secrets::StoreKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormKind {
    Ssh,
    Telnet,
    Serial,
    Local,
    Sim,
    Rdp,
    Vnc,
    Web,
}

pub const BAUDS: [u32; 11] = [
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 115_200, 230_400, 460_800, 921_600,
];

/// A secret field: shows "stored" until the user types or clears it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecretField {
    pub stored: bool,
    pub value: String,
    pub clear: bool,
}

impl SecretField {
    pub fn edit(&self) -> SecretEdit {
        if self.clear {
            SecretEdit::Clear
        } else if self.value.is_empty() {
            SecretEdit::Keep
        } else {
            SecretEdit::Set(self.value.clone())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    /// `None` for a new session.
    pub id: Option<String>,
    pub kind: FormKind,
    pub name: String,
    pub folder: String,
    pub host: String,
    pub port: String,
    pub username: String,
    pub auth: SshAuth,
    pub key_path: String,
    pub password: SecretField,
    pub passphrase: SecretField,
    pub jumps: Vec<String>,
    pub keepalive: String,
    pub legacy: bool,
    pub color: Option<TagColor>,
    pub shell: String,
    pub error: Option<&'static str>,
    pub sim_flavor: SimFlavor,
    /// An imported session type facterm cannot open: kept as is.
    pub keep: Option<SessionKind>,
    pub telnet_port: String,
    pub newline: Newline,
    pub telnet_keepalive: String,
    pub serial: SerialProfile,
    pub serial_baud: String,
    /// Ports found on this machine (for the picker).
    pub ports: Vec<String>,
    pub proxy_kind: Option<ProxyKind>,
    pub proxy_host: String,
    pub proxy_port: String,
    pub proxy_user: String,
    pub proxy_password: SecretField,
    pub proxy_command: String,
    /// Log to file: `None` follows the global setting.
    pub log: Option<bool>,
    /// The profile being edited: fields the form does not show are kept.
    pub original: Option<SessionProfile>,
    pub notes: String,
    pub forwards: Vec<PortForward>,
    pub agent_forwarding: bool,
    pub compression: bool,
    pub rdp: RdpProfile,
    pub rdp_port: String,
    pub vnc: VncProfile,
    pub vnc_port: String,
    pub url: String,
}

impl Form {
    pub fn new(folder: &str) -> Form {
        Form {
            id: None,
            kind: FormKind::Ssh,
            name: String::new(),
            folder: folder.to_string(),
            host: String::new(),
            port: "22".into(),
            username: String::new(),
            auth: SshAuth::Password,
            key_path: String::new(),
            password: SecretField::default(),
            passphrase: SecretField::default(),
            jumps: Vec::new(),
            keepalive: "15".into(),
            legacy: false,
            color: None,
            shell: String::new(),
            error: None,
            sim_flavor: SimFlavor::Linux,
            keep: None,
            telnet_port: "23".into(),
            newline: Newline::CrLf,
            telnet_keepalive: "60".into(),
            serial: SerialProfile::default(),
            serial_baud: "9600".into(),
            ports: Vec::new(),
            proxy_kind: None,
            proxy_host: String::new(),
            proxy_port: "1080".into(),
            proxy_user: String::new(),
            proxy_password: SecretField::default(),
            proxy_command: String::new(),
            log: None,
            original: None,
            notes: String::new(),
            forwards: Vec::new(),
            agent_forwarding: false,
            compression: false,
            rdp: RdpProfile::default(),
            rdp_port: "3389".into(),
            vnc: VncProfile::default(),
            vnc_port: "5900".into(),
            url: String::new(),
        }
    }

    pub fn from_profile(p: &SessionProfile, has_password: bool, has_passphrase: bool) -> Form {
        let mut f = Form::new(&p.folder);
        f.id = Some(p.id.clone());
        f.name = p.name.clone();
        f.color = p.color;
        f.notes = p.notes.clone();
        f.original = Some(p.clone());
        match &p.kind {
            SessionKind::Ssh(s) => {
                f.kind = FormKind::Ssh;
                f.host = s.host.clone();
                f.port = s.port.to_string();
                f.username = s.username.clone();
                f.auth = s.auth;
                f.key_path = s.key_path.clone().unwrap_or_default();
                f.jumps = s.jumps.clone();
                f.keepalive = s.keepalive_secs.to_string();
                f.legacy = s.legacy_algorithms;
                f.set_proxy(s.proxy.as_ref());
                f.forwards = s.forwards.clone();
                f.agent_forwarding = s.agent_forwarding;
                f.compression = s.compression;
            }
            SessionKind::Rdp(r) => {
                f.kind = FormKind::Rdp;
                f.host = r.host.clone();
                f.username = r.username.clone();
                f.rdp = r.clone();
                f.rdp_port = r.port.to_string();
            }
            SessionKind::Vnc(v) => {
                f.kind = FormKind::Vnc;
                f.host = v.host.clone();
                f.username = v.username.clone();
                f.vnc = v.clone();
                f.vnc_port = v.port.to_string();
            }
            SessionKind::Web(w) => {
                f.kind = FormKind::Web;
                f.url = w.url.clone();
            }
            SessionKind::Telnet(t) => {
                f.kind = FormKind::Telnet;
                f.host = t.host.clone();
                f.telnet_port = t.port.to_string();
                f.newline = t.newline;
                f.telnet_keepalive = t.keepalive_secs.to_string();
                f.set_proxy(t.proxy.as_ref());
            }
            SessionKind::Serial(sp) => {
                f.kind = FormKind::Serial;
                f.serial = sp.clone();
                f.serial_baud = sp.baud.to_string();
            }
            SessionKind::Local { shell } => {
                f.kind = FormKind::Local;
                f.shell = shell.clone().unwrap_or_default();
            }
            SessionKind::Unsupported { .. } => f.keep = Some(p.kind.clone()),
            SessionKind::Sim {
                flavor,
                host,
                username,
            } => {
                f.kind = FormKind::Sim;
                f.sim_flavor = *flavor;
                f.host = host.clone();
                f.username = username.clone();
            }
        }
        f.password.stored = has_password;
        f.passphrase.stored = has_passphrase;
        f
    }

    fn set_proxy(&mut self, p: Option<&ProxyConfig>) {
        if let Some(p) = p {
            self.proxy_kind = Some(p.kind);
            self.proxy_host = p.host.clone();
            self.proxy_port = p.port.to_string();
            self.proxy_user = p.username.clone();
            self.proxy_command = p.command.clone();
        }
    }

    fn proxy(&self) -> Option<ProxyConfig> {
        self.proxy_kind.map(|kind| ProxyConfig {
            kind,
            host: self.proxy_host.trim().to_string(),
            port: self.proxy_port.trim().parse().unwrap_or(1080),
            username: self.proxy_user.trim().to_string(),
            command: self.proxy_command.trim().to_string(),
        })
    }

    fn validate_proxy(&self) -> Result<(), &'static str> {
        match self.proxy_kind {
            None => Ok(()),
            Some(ProxyKind::Command) if self.proxy_command.trim().is_empty() => {
                Err("Proxy command is required.")
            }
            Some(ProxyKind::Command) => Ok(()),
            Some(_) if self.proxy_host.trim().is_empty() => Err("Proxy host is required."),
            Some(_) if !matches!(self.proxy_port.trim().parse::<u16>(), Ok(p) if p > 0) => {
                Err("Proxy port must be a number from 1 to 65535.")
            }
            Some(_) => Ok(()),
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.name.trim().is_empty() {
            return Err("Name is required.");
        }
        if self.keep.is_some() {
            return Ok(());
        }
        if self.kind == FormKind::Ssh {
            if self.host.trim().is_empty() {
                return Err("Host is required.");
            }
            if !matches!(self.port.trim().parse::<u16>(), Ok(p) if p > 0) {
                return Err("Port must be a number from 1 to 65535.");
            }
            if self.username.trim().is_empty() {
                return Err("Username is required.");
            }
            if self.auth == SshAuth::Key && self.key_path.trim().is_empty() {
                return Err("Choose a key file.");
            }
            if self.keepalive.trim().parse::<u32>().is_err() {
                return Err("Keep alive must be a number of seconds (0 turns it off).");
            }
            if let Some(id) = &self.id
                && self.jumps.contains(id)
            {
                return Err("A session cannot be its own jump host.");
            }
            self.validate_proxy()?;
        }
        if self.kind == FormKind::Telnet {
            if self.host.trim().is_empty() {
                return Err("Host is required.");
            }
            if !matches!(self.telnet_port.trim().parse::<u16>(), Ok(p) if p > 0) {
                return Err("Port must be a number from 1 to 65535.");
            }
            if self.telnet_keepalive.trim().parse::<u32>().is_err() {
                return Err("Keep alive must be a number of seconds (0 turns it off).");
            }
            self.validate_proxy()?;
        }
        if self.kind == FormKind::Ssh {
            for fw in &self.forwards {
                if let Some(e) = fw.validate().first() {
                    let _ = e;
                    return Err("A port forward is incomplete: check its ports and destination.");
                }
            }
        }
        if matches!(self.kind, FormKind::Rdp | FormKind::Vnc) {
            if self.host.trim().is_empty() {
                return Err("Host is required.");
            }
            let port = if self.kind == FormKind::Rdp {
                &self.rdp_port
            } else {
                &self.vnc_port
            };
            if !matches!(port.trim().parse::<u16>(), Ok(p) if p > 0) {
                return Err("Port must be a number from 1 to 65535.");
            }
        }
        if self.kind == FormKind::Web {
            let u = self.url.trim();
            if !(u.starts_with("http://") || u.starts_with("https://")) {
                return Err("The address must start with http:// or https://.");
            }
        }
        if self.kind == FormKind::Serial {
            if !matches!(self.serial_baud.trim().parse::<u32>(), Ok(b) if b > 0) {
                return Err("Speed must be a number of bits per second.");
            }
            if self
                .serial
                .port
                .as_deref()
                .is_some_and(|p| p.trim().is_empty())
            {
                return Err("Choose a serial port, or let facterm ask when connecting.");
            }
        }
        Ok(())
    }

    /// The profile to save. Call [`Form::validate`] first.
    pub fn to_profile(&self, id: String) -> SessionProfile {
        let old_ssh = self
            .original
            .as_ref()
            .and_then(|p| p.ssh().cloned())
            .unwrap_or_default();
        let kind = if let Some(k) = &self.keep {
            k.clone()
        } else {
            match self.kind {
                FormKind::Sim => SessionKind::Sim {
                    flavor: self.sim_flavor,
                    host: self.host.trim().to_string(),
                    username: self.username.trim().to_string(),
                },
                FormKind::Ssh => SessionKind::Ssh(SshProfile {
                    host: self.host.trim().to_string(),
                    port: self.port.trim().parse().unwrap_or(22),
                    username: self.username.trim().to_string(),
                    auth: self.auth,
                    key_path: Some(self.key_path.trim().to_string()).filter(|k| !k.is_empty()),
                    jumps: self.jumps.clone(),
                    keepalive_secs: self.keepalive.trim().parse().unwrap_or(15),
                    legacy_algorithms: self.legacy,
                    proxy: self.proxy(),
                    forwards: self.forwards.clone(),
                    agent_forwarding: self.agent_forwarding,
                    compression: self.compression,
                    keepalive_count_max: old_ssh.keepalive_count_max,
                }),
                FormKind::Rdp => SessionKind::Rdp(RdpProfile {
                    host: self.host.trim().to_string(),
                    port: self.rdp_port.trim().parse().unwrap_or(3389),
                    username: self.username.trim().to_string(),
                    domain: self.rdp.domain.trim().to_string(),
                    gateway: self.rdp.gateway.trim().to_string(),
                    ..self.rdp.clone()
                }),
                FormKind::Vnc => SessionKind::Vnc(VncProfile {
                    host: self.host.trim().to_string(),
                    port: self.vnc_port.trim().parse().unwrap_or(5900),
                    username: self.username.trim().to_string(),
                    ..self.vnc.clone()
                }),
                FormKind::Web => SessionKind::Web(WebProfile {
                    url: self.url.trim().to_string(),
                }),
                FormKind::Telnet => SessionKind::Telnet(TelnetProfile {
                    host: self.host.trim().to_string(),
                    port: self.telnet_port.trim().parse().unwrap_or(23),
                    newline: self.newline,
                    keepalive_secs: self.telnet_keepalive.trim().parse().unwrap_or(60),
                    proxy: self.proxy(),
                }),
                FormKind::Serial => SessionKind::Serial(SerialProfile {
                    port: self.serial.port.as_ref().map(|p| p.trim().to_string()),
                    baud: self.serial_baud.trim().parse().unwrap_or(9600),
                    ..self.serial.clone()
                }),
                FormKind::Local => SessionKind::Local {
                    shell: Some(self.shell.trim().to_string()).filter(|s| !s.is_empty()),
                },
            }
        };
        let base = self.original.clone().unwrap_or_default();
        SessionProfile {
            id,
            name: self.name.trim().to_string(),
            folder: normalize_folder(&self.folder),
            color: self.color,
            kind,
            notes: self.notes.trim().to_string(),
            ..base
        }
    }
}

/// Saved SSH sessions that can be used as jump hosts for `self_id`.
pub fn jump_candidates<'a>(lib: &'a Library, self_id: Option<&str>) -> Vec<&'a SessionProfile> {
    let mut v: Vec<&SessionProfile> = lib
        .profiles
        .iter()
        .filter(|p| p.ssh().is_some() && Some(p.id.as_str()) != self_id)
        .collect();
    v.sort_by(|a, b| facterm_core::library::natural_cmp(&a.name, &b.name));
    v
}

pub enum Outcome {
    Cancel,
    Save { connect: bool },
}

pub fn store_note(kind: StoreKind) -> &'static str {
    match kind {
        StoreKind::Keychain => "Passwords are stored in the system keychain.",
        StoreKind::EncryptedFile => {
            "No system keychain found: passwords are stored in an encrypted file on this computer (weaker)."
        }
        StoreKind::Memory => "Passwords are kept only until facterm quits.",
    }
}

fn secret_row(ui: &mut egui::Ui, label: &str, f: &mut SecretField, t: &Tokens) {
    ui.label(label);
    ui.horizontal(|ui| {
        let hint = if f.stored && !f.clear {
            "•••••• (saved)"
        } else {
            ""
        };
        let w = ui.available_width() - if f.stored { 54.0 } else { 0.0 };
        let r = ui.add_sized(
            [w, 24.0],
            egui::TextEdit::singleline(&mut f.value)
                .password(true)
                .hint_text(hint),
        );
        if r.changed() {
            f.clear = false;
        }
        if f.stored
            && !f.clear
            && ui
                .add(egui::Button::new(egui::RichText::new("Clear").color(t.text_dim)).frame(false))
                .on_hover_text("Forget the saved value")
                .clicked()
        {
            f.clear = true;
            f.value.clear();
        }
    });
}

/// Edits a list of SSH port forwards in place.
pub fn forwards_editor(ui: &mut egui::Ui, list: &mut Vec<PortForward>, t: &Tokens) {
    ui.label(
        egui::RichText::new(
            "Local: a port here reaches a host through the server. Remote: a port on the server reaches a host through this computer. Dynamic: a SOCKS4/5 proxy here.",
        )
        .color(t.text_dim)
        .size(11.0),
    );
    let mut remove = None;
    for (i, fw) in list.iter_mut().enumerate() {
        ui.push_id(("fw", i), |ui| {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("kind")
                    .width(84.0)
                    .selected_text(match fw.kind {
                        ForwardKind::Local => "Local",
                        ForwardKind::Remote => "Remote",
                        ForwardKind::Dynamic => "Dynamic",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut fw.kind, ForwardKind::Local, "Local");
                        ui.selectable_value(&mut fw.kind, ForwardKind::Remote, "Remote");
                        ui.selectable_value(&mut fw.kind, ForwardKind::Dynamic, "Dynamic");
                    });
                ui.add_sized(
                    [88.0, 22.0],
                    egui::TextEdit::singleline(&mut fw.bind_address).hint_text("127.0.0.1"),
                )
                .on_hover_text("Listen address (empty: loopback only)");
                ui.add(egui::DragValue::new(&mut fw.bind_port).range(0..=65535))
                    .on_hover_text("Listen port");
                if fw.kind != ForwardKind::Dynamic {
                    ui.label("→");
                    ui.add_sized(
                        [110.0, 22.0],
                        egui::TextEdit::singleline(&mut fw.dest_host).hint_text("host"),
                    );
                    ui.add(egui::DragValue::new(&mut fw.dest_port).range(0..=65535));
                }
                if crate::ui::kit::icon_button_sized(
                    ui,
                    crate::ui::icons::X,
                    "Remove",
                    false,
                    true,
                    22.0,
                    t,
                )
                .clicked()
                {
                    remove = Some(i);
                }
            });
            ui.horizontal(|ui| {
                ui.add_sized(
                    [200.0, 20.0],
                    egui::TextEdit::singleline(&mut fw.label).hint_text("label (optional)"),
                );
                ui.checkbox(&mut fw.auto_start, "Start with the session");
                if let Some(e) = fw.validate().first() {
                    ui.colored_label(t.warning, e);
                }
            });
        });
    }
    if let Some(i) = remove {
        list.remove(i);
    }
    if crate::ui::kit::secondary_button(ui, "Add forward", t).clicked() {
        list.push(PortForward::default());
    }
}

/// Draw the dialog; returns what the user chose this frame.
pub fn show(
    ctx: &egui::Context,
    form: &mut Form,
    lib: &Library,
    store: StoreKind,
    t: &Tokens,
) -> Option<Outcome> {
    let mut out = None;
    let title = if form.id.is_some() {
        "Edit session"
    } else {
        "New session"
    };
    let modal = egui::Modal::new(egui::Id::unique("session-dialog"))
        .frame(egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::same(22)))
        .show(ctx, |ui| {
            ui.set_width(520.0);
            crate::ui::kit::title(ui, title);
            ui.add_space(8.0);
            if let Some(SessionKind::Unsupported { kind_name, .. }) = &form.keep {
                ui.label(
                    egui::RichText::new(format!(
                        "IMPORTED · This MobaXterm {kind_name} session cannot be opened by facterm. You can rename it, move it or change its colour."
                    ))
                    .color(t.warning)
                    .size(11.0),
                );
            }
            let editable = form.keep.is_none();
            ui.add_enabled_ui(editable, |ui| {
            {
                use crate::ui::icons as ic;
                let changed = crate::ui::kit::segmented(
                    ui,
                    &mut form.kind,
                    &[
                        (FormKind::Ssh, Some(ic::HARD_DRIVE), "SSH"),
                        (FormKind::Telnet, Some(ic::PLUGS), "Telnet"),
                        (FormKind::Serial, Some(ic::USB), "Serial"),
                        (FormKind::Local, Some(ic::TERMINAL), "Local shell"),
                        (FormKind::Sim, Some(ic::FLASK), "Sim"),
                        (FormKind::Rdp, Some(ic::DESKTOP), "RDP"),
                        (FormKind::Vnc, Some(ic::DESKTOP), "VNC"),
                        (FormKind::Web, Some(ic::GLOBE), "Web"),
                    ],
                    t,
                );
                if changed && form.kind == FormKind::Serial && form.ports.is_empty() {
                    form.ports = facterm_transports::serial::list_ports()
                        .into_iter()
                        .map(|p| p.name)
                        .collect();
                }
            }
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(match form.kind {
                    FormKind::Ssh => "REAL · An SSH connection, with SFTP file browsing.",
                    FormKind::Telnet => "REAL · A Telnet connection (unencrypted).",
                    FormKind::Serial => "REAL · A serial console (USB or built-in port).",
                    FormKind::Local => "REAL · A shell on this computer.",
                    FormKind::Sim => "SIMULATED · A practice device inside facterm. Nothing is sent over the network.",
                    FormKind::Rdp => "REAL · Remote Desktop, opened with the system's RDP client.",
                    FormKind::Vnc => "REAL · A VNC (RFB) remote desktop, shown inside facterm.",
                    FormKind::Web => "REAL · A web page (device admin UI), opened in your browser.",
                })
                .color(if form.kind == FormKind::Sim { t.warning } else { t.text_dim })
                .size(11.0),
            );
            });
            ui.add_space(6.0);
            egui::Grid::new("session-form")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .min_col_width(110.0)
                .show(ui, |ui| {
                    ui.label("Name");
                    let name = ui.add_sized(
                        [320.0, 24.0],
                        egui::TextEdit::singleline(&mut form.name).hint_text("core-router-1"),
                    );
                    if ui.memory(|m| m.focused().is_none()) {
                        name.request_focus();
                    }
                    ui.end_row();
                    ui.label("Folder");
                    ui.add_sized(
                        [320.0, 24.0],
                        egui::TextEdit::singleline(&mut form.folder)
                            .hint_text("Production/EU  (optional)"),
                    );
                    ui.end_row();
                    match form.kind {
                        _ if form.keep.is_some() => {}
                        FormKind::Sim => {
                            ui.label("Device");
                            crate::ui::kit::segmented(
                                ui,
                                &mut form.sim_flavor,
                                &[(SimFlavor::Linux, None, "Linux server"), (SimFlavor::Cisco, None, "Cisco IOS")],
                                t,
                            );
                            ui.end_row();
                            ui.label("Address");
                            ui.add_sized(
                                [320.0, 24.0],
                                egui::TextEdit::singleline(&mut form.host)
                                    .hint_text("10.20.0.11 (shown inside the device)")
                                    .font(egui::TextStyle::Monospace),
                            );
                            ui.end_row();
                            if form.sim_flavor == SimFlavor::Linux {
                                ui.label("Username");
                                ui.add_sized(
                                    [320.0, 24.0],
                                    egui::TextEdit::singleline(&mut form.username).hint_text("admin"),
                                );
                                ui.end_row();
                            }
                        }
                        FormKind::Ssh => {
                            ui.label("Host");
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [230.0, 24.0],
                                    egui::TextEdit::singleline(&mut form.host)
                                        .hint_text("10.0.0.1")
                                        .font(egui::TextStyle::Monospace),
                                );
                                ui.label("Port");
                                ui.add_sized(
                                    [50.0, 24.0],
                                    egui::TextEdit::singleline(&mut form.port),
                                );
                            });
                            ui.end_row();
                            ui.label("Username");
                            ui.add_sized(
                                [320.0, 24.0],
                                egui::TextEdit::singleline(&mut form.username).hint_text("admin"),
                            );
                            ui.end_row();
                            ui.label("Authentication");
                            {
                                use crate::ui::icons as ic;
                                crate::ui::kit::segmented(
                                    ui,
                                    &mut form.auth,
                                    &[
                                        (SshAuth::Password, Some(ic::KEY), "Password"),
                                        (SshAuth::Key, Some(ic::SHIELD), "Key file"),
                                        (SshAuth::Agent, None, "SSH agent"),
                                    ],
                                    t,
                                );
                            }
                            ui.end_row();
                        }
                        FormKind::Telnet => {
                            ui.label("Host");
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [230.0, 24.0],
                                    egui::TextEdit::singleline(&mut form.host)
                                        .hint_text("10.0.0.1")
                                        .font(egui::TextStyle::Monospace),
                                );
                                ui.label("Port");
                                ui.add_sized(
                                    [50.0, 24.0],
                                    egui::TextEdit::singleline(&mut form.telnet_port),
                                );
                            });
                            ui.end_row();
                            ui.label("Return sends");
                            crate::ui::kit::segmented(
                                ui,
                                &mut form.newline,
                                &[(Newline::CrLf, None, "CR LF"), (Newline::CrNul, None, "CR NUL")],
                                t,
                            );
                            ui.end_row();
                            ui.label("Keep alive every");
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [44.0, 22.0],
                                    egui::TextEdit::singleline(&mut form.telnet_keepalive),
                                );
                                ui.label("s (0 = off)");
                            });
                            ui.end_row();
                        }
                        FormKind::Serial => {
                            ui.label("Port");
                            ui.horizontal(|ui| {
                                let shown = form
                                    .serial
                                    .port
                                    .clone()
                                    .unwrap_or_else(|| "Choose when connecting".into());
                                egui::ComboBox::from_id_salt("serial-port")
                                    .width(230.0)
                                    .selected_text(shown)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            &mut form.serial.port,
                                            None,
                                            "Choose when connecting",
                                        );
                                        for p in &form.ports {
                                            ui.selectable_value(
                                                &mut form.serial.port,
                                                Some(p.clone()),
                                                p,
                                            );
                                        }
                                    });
                                if crate::ui::kit::icon_button(ui, crate::ui::icons::REFRESH, "Look for ports again", false, t).clicked() {
                                    form.ports = facterm_transports::serial::list_ports()
                                        .into_iter()
                                        .map(|p| p.name)
                                        .collect();
                                }
                            });
                            ui.end_row();
                            ui.label("Speed");
                            ui.horizontal(|ui| {
                                egui::ComboBox::from_id_salt("serial-baud")
                                    .width(110.0)
                                    .selected_text(form.serial_baud.clone())
                                    .show_ui(ui, |ui| {
                                        for b in BAUDS {
                                            ui.selectable_value(
                                                &mut form.serial_baud,
                                                b.to_string(),
                                                b.to_string(),
                                            );
                                        }
                                    });
                                ui.label("or");
                                ui.add_sized(
                                    [80.0, 22.0],
                                    egui::TextEdit::singleline(&mut form.serial_baud),
                                )
                                .on_hover_text("Custom speed");
                            });
                            ui.end_row();
                            ui.label("Data / stop bits");
                            ui.horizontal(|ui| {
                                use crate::ui::kit::segmented;
                                segmented(
                                    ui,
                                    &mut form.serial.data_bits,
                                    &[(5u8, None, "5"), (6, None, "6"), (7, None, "7"), (8, None, "8")],
                                    t,
                                );
                                ui.add_space(8.0);
                                segmented(ui, &mut form.serial.stop_bits, &[(1u8, None, "1"), (2, None, "2")], t);
                            });
                            ui.end_row();
                            ui.label("Parity");
                            crate::ui::kit::segmented(
                                ui,
                                &mut form.serial.parity,
                                &[(Parity::None, None, "None"), (Parity::Odd, None, "Odd"), (Parity::Even, None, "Even")],
                                t,
                            );
                            ui.end_row();
                            ui.label("Flow control");
                            crate::ui::kit::segmented(
                                ui,
                                &mut form.serial.flow,
                                &[(Flow::None, None, "None"), (Flow::XonXoff, None, "XON/XOFF"), (Flow::RtsCts, None, "RTS/CTS")],
                                t,
                            );
                            ui.end_row();
                        }
                        FormKind::Rdp | FormKind::Vnc => {
                            let rdp = form.kind == FormKind::Rdp;
                            ui.label("Host");
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [230.0, 24.0],
                                    egui::TextEdit::singleline(&mut form.host)
                                        .hint_text("10.0.0.20")
                                        .font(egui::TextStyle::Monospace),
                                );
                                ui.label("Port");
                                let port = if rdp { &mut form.rdp_port } else { &mut form.vnc_port };
                                ui.add_sized([50.0, 24.0], egui::TextEdit::singleline(port));
                            });
                            ui.end_row();
                            ui.label("Username");
                            ui.add_sized(
                                [320.0, 24.0],
                                egui::TextEdit::singleline(&mut form.username)
                                    .hint_text(if rdp { "Administrator" } else { "optional" }),
                            );
                            ui.end_row();
                            if rdp {
                                ui.label("Domain");
                                ui.add_sized(
                                    [320.0, 24.0],
                                    egui::TextEdit::singleline(&mut form.rdp.domain).hint_text("optional"),
                                );
                                ui.end_row();
                                ui.label("Gateway");
                                ui.add_sized(
                                    [320.0, 24.0],
                                    egui::TextEdit::singleline(&mut form.rdp.gateway)
                                        .hint_text("RD Gateway host (optional)"),
                                );
                                ui.end_row();
                                ui.label("Display");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut form.rdp.fullscreen, "Full screen");
                                    let mut fixed = form.rdp.width.is_some();
                                    if ui.checkbox(&mut fixed, "Fixed size").changed() {
                                        form.rdp.width = fixed.then_some(1600);
                                        form.rdp.height = fixed.then_some(900);
                                    }
                                    if let (Some(w), Some(h)) = (&mut form.rdp.width, &mut form.rdp.height) {
                                        ui.add(egui::DragValue::new(w).range(640..=7680));
                                        ui.label("×");
                                        ui.add(egui::DragValue::new(h).range(480..=4320));
                                    }
                                });
                                ui.end_row();
                                ui.label("Redirect");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut form.rdp.clipboard, "Clipboard");
                                    ui.checkbox(&mut form.rdp.drives, "Drives");
                                    ui.checkbox(&mut form.rdp.audio, "Audio");
                                    ui.checkbox(&mut form.rdp.admin, "Admin session");
                                });
                                ui.end_row();
                            } else {
                                ui.label("Options");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut form.vnc.view_only, "View only");
                                    ui.checkbox(&mut form.vnc.shared, "Shared session");
                                });
                                ui.end_row();
                                ui.label("Through SSH");
                                let shown = form
                                    .vnc
                                    .ssh_tunnel
                                    .as_deref()
                                    .and_then(|id| lib.get(id))
                                    .map(|p| p.name.clone())
                                    .unwrap_or_else(|| "Direct connection".into());
                                egui::ComboBox::from_id_salt("vnc-tunnel")
                                    .width(230.0)
                                    .selected_text(shown)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut form.vnc.ssh_tunnel, None, "Direct connection");
                                        for c in jump_candidates(lib, form.id.as_deref()) {
                                            ui.selectable_value(&mut form.vnc.ssh_tunnel, Some(c.id.clone()), &c.name);
                                        }
                                    });
                                ui.end_row();
                            }
                        }
                        FormKind::Web => {
                            ui.label("Address");
                            ui.add_sized(
                                [320.0, 24.0],
                                egui::TextEdit::singleline(&mut form.url)
                                    .hint_text("https://10.0.0.1/")
                                    .font(egui::TextStyle::Monospace),
                            );
                            ui.end_row();
                        }
                        FormKind::Local => {
                            ui.label("Shell");
                            ui.add_sized(
                                [320.0, 24.0],
                                egui::TextEdit::singleline(&mut form.shell)
                                    .hint_text("default shell (leave empty)")
                                    .font(egui::TextStyle::Monospace),
                            );
                            ui.end_row();
                        }
                    }
                });
            if matches!(form.kind, FormKind::Rdp | FormKind::Vnc) && form.keep.is_none() {
                ui.add_space(4.0);
                secret_row(
                    ui,
                    "Password (leave empty to be asked when connecting)",
                    &mut form.password,
                    t,
                );
            }
            if form.kind == FormKind::Ssh && form.keep.is_none() {
                ui.add_space(4.0);
                match form.auth {
                    SshAuth::Password => secret_row(
                        ui,
                        "Password (leave empty to type it in the terminal)",
                        &mut form.password,
                        t,
                    ),
                    SshAuth::Key => {
                        ui.label("Key file");
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [ui.available_width() - 80.0, 24.0],
                                egui::TextEdit::singleline(&mut form.key_path)
                                    .hint_text("~/.ssh/id_ed25519")
                                    .font(egui::TextStyle::Monospace),
                            );
                            // The text field always works, even where no native
                            // file dialog exists (e.g. Linux without a desktop portal).
                            if crate::ui::kit::icon_button(ui, crate::ui::icons::FOLDER_SIMPLE, "Browse…", false, t).clicked()
                                && let Some(p) = rfd::FileDialog::new()
                                    .set_title("Choose a private key")
                                    .pick_file()
                            {
                                form.key_path = p.to_string_lossy().into_owned();
                            }
                        });
                        secret_row(
                            ui,
                            "Passphrase (leave empty to type it when needed)",
                            &mut form.passphrase,
                            t,
                        );
                    }
                    SshAuth::Agent => {
                        ui.label(
                            egui::RichText::new(if cfg!(windows) {
                                "Uses the keys in the OpenSSH agent service or Pageant."
                            } else {
                                "Uses the keys loaded in your running SSH agent (SSH_AUTH_SOCK)."
                            })
                            .color(t.text_dim),
                        );
                    }
                }
                ui.add_space(6.0);
                ui.collapsing("Jump hosts, keep alive, legacy devices", |ui| {
                    ui.label(
                        egui::RichText::new("Connect through these saved SSH sessions, in order:")
                            .color(t.text_dim)
                            .size(11.0),
                    );
                    let mut remove = None;
                    let mut swap = None;
                    for (i, j) in form.jumps.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let name = lib
                                .get(j)
                                .map(|p| p.name.as_str())
                                .unwrap_or("(deleted session)");
                            ui.label(format!("{}. {name}", i + 1));
                            use crate::ui::{icons as ic, kit};
                            if i > 0 && kit::icon_button_sized(ui, ic::CARET_UP, "Earlier", false, true, 22.0, t).clicked() {
                                swap = Some((i - 1, i));
                            }
                            if i + 1 < form.jumps.len()
                                && kit::icon_button_sized(ui, ic::CARET_DOWN, "Later", false, true, 22.0, t).clicked()
                            {
                                swap = Some((i, i + 1));
                            }
                            if kit::icon_button_sized(ui, ic::X, "Remove", false, true, 22.0, t).clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some((a, b)) = swap {
                        form.jumps.swap(a, b);
                    }
                    if let Some(i) = remove {
                        form.jumps.remove(i);
                    }
                    let candidates = jump_candidates(lib, form.id.as_deref());
                    egui::ComboBox::from_id_salt("add-jump")
                        .selected_text("Add jump host…")
                        .show_ui(ui, |ui| {
                            if candidates.is_empty() {
                                ui.label("Save another SSH session first.");
                            }
                            for c in candidates {
                                if !form.jumps.contains(&c.id)
                                    && ui.selectable_label(false, &c.name).clicked()
                                {
                                    form.jumps.push(c.id.clone());
                                }
                            }
                        });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Keep alive every");
                        ui.add_sized(
                            [44.0, 22.0],
                            egui::TextEdit::singleline(&mut form.keepalive),
                        );
                        ui.label("s (0 = off)");
                    });
                    ui.checkbox(&mut form.legacy, "Allow legacy algorithms (SHA-1, CBC)")
                        .on_hover_text("Only for old devices. Weaker security.");
                    ui.checkbox(&mut form.agent_forwarding, "Forward the SSH agent")
                        .on_hover_text("The server can use your agent's keys while you are connected. Only for hosts you trust.");
                    ui.checkbox(&mut form.compression, "Compression (zlib)");
                });
                let title = if form.forwards.is_empty() {
                    "Port forwarding".to_string()
                } else {
                    format!("Port forwarding ({})", form.forwards.len())
                };
                ui.collapsing(title, |ui| forwards_editor(ui, &mut form.forwards, t));
            }
            if matches!(form.kind, FormKind::Ssh | FormKind::Telnet) && form.keep.is_none() {
                ui.collapsing("Proxy", |ui| {
                    crate::ui::kit::segmented(
                        ui,
                        &mut form.proxy_kind,
                        &[
                            (None, None, "None"),
                            (Some(ProxyKind::Socks5), None, "SOCKS5"),
                            (Some(ProxyKind::Socks4), None, "SOCKS4"),
                            (Some(ProxyKind::Http), None, "HTTP"),
                            (Some(ProxyKind::Command), None, "Command"),
                        ],
                        t,
                    );
                    match form.proxy_kind {
                        None => {}
                        Some(ProxyKind::Command) => {
                            ui.add_sized(
                                [ui.available_width(), 24.0],
                                egui::TextEdit::singleline(&mut form.proxy_command)
                                    .hint_text("nc -X 5 -x proxy:1080 %host %port")
                                    .font(egui::TextStyle::Monospace),
                            );
                            ui.label(
                                egui::RichText::new("%host, %port and %user are replaced. Runs with sh (cmd on Windows).")
                                    .color(t.text_dim)
                                    .size(11.0),
                            );
                        }
                        Some(_) => {
                            ui.horizontal(|ui| {
                                ui.label("Host");
                                ui.add_sized([200.0, 22.0], egui::TextEdit::singleline(&mut form.proxy_host));
                                ui.label("Port");
                                ui.add_sized([56.0, 22.0], egui::TextEdit::singleline(&mut form.proxy_port));
                            });
                            ui.horizontal(|ui| {
                                ui.label("User");
                                ui.add_sized(
                                    [200.0, 22.0],
                                    egui::TextEdit::singleline(&mut form.proxy_user).hint_text("optional"),
                                );
                            });
                            secret_row(ui, "Proxy password (optional)", &mut form.proxy_password, t);
                        }
                    }
                });
            }
            ui.collapsing("Notes", |ui| {
                ui.add_sized(
                    [ui.available_width(), 52.0],
                    egui::TextEdit::multiline(&mut form.notes).hint_text("Description, rack, contract…"),
                );
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                crate::ui::kit::field_label(ui, "Log to file", 110.0);
                crate::ui::kit::segmented(
                    ui,
                    &mut form.log,
                    &[(None, None, "As in Settings"), (Some(true), None, "Always"), (Some(false), None, "Never")],
                    t,
                );
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                crate::ui::kit::field_label(ui, "Colour", 110.0);
                if ui.selectable_label(form.color.is_none(), "none").clicked() {
                    form.color = None;
                }
                for c in TagColor::ALL {
                    let [r, g, b] = c.rgb();
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
                    ui.painter().circle_filled(
                        rect.center(),
                        7.0,
                        egui::Color32::from_rgb(r, g, b),
                    );
                    if form.color == Some(c) {
                        ui.painter().circle_stroke(
                            rect.center(),
                            8.5,
                            egui::Stroke::new(1.5, t.accent),
                        );
                    }
                    if resp.clicked() {
                        form.color = Some(c);
                    }
                }
            });
            ui.add_space(8.0);
            if let Some(e) = form.error {
                ui.colored_label(t.danger, e);
            }
            ui.label(
                egui::RichText::new(store_note(store))
                    .color(t.text_dim)
                    .size(11.0),
            );
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                use crate::ui::{icons as ic, kit};
                if kit::primary_button_icon(ui, ic::PLUG, "Save & connect", t).clicked() || enter {
                    out = Some(Outcome::Save { connect: true });
                }
                if kit::secondary_button(ui, "Save", t).clicked() {
                    out = Some(Outcome::Save { connect: false });
                }
                if kit::secondary_button(ui, "Cancel", t).clicked() {
                    out = Some(Outcome::Cancel);
                }
            });
        });
    if modal.should_close() && out.is_none() {
        out = Some(Outcome::Cancel);
    }
    if let Some(Outcome::Save { .. }) = out
        && let Err(e) = form.validate()
    {
        form.error = Some(e);
        return None;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled() -> Form {
        let mut f = Form::new("");
        f.name = " rtr ".into();
        f.host = "10.0.0.1".into();
        f.username = "admin".into();
        f
    }

    #[test]
    fn form_validation_messages() {
        let mut f = Form::new("");
        assert_eq!(f.validate(), Err("Name is required."));
        f.name = "x".into();
        assert_eq!(f.validate(), Err("Host is required."));
        f.host = "h".into();
        f.port = "0".into();
        assert!(f.validate().unwrap_err().starts_with("Port"));
        f.port = "22".into();
        assert_eq!(f.validate(), Err("Username is required."));
        f.username = "u".into();
        f.auth = SshAuth::Key;
        assert_eq!(f.validate(), Err("Choose a key file."));
        f.auth = SshAuth::Agent;
        assert_eq!(f.validate(), Ok(()));
        f.kind = FormKind::Local;
        f.host.clear();
        assert_eq!(f.validate(), Ok(()), "local needs only a name");
    }

    #[test]
    fn form_roundtrip_keeps_other_type_fields() {
        let mut f = filled();
        f.kind = FormKind::Local;
        f.kind = FormKind::Ssh;
        assert_eq!(f.host, "10.0.0.1");
        let p = f.to_profile("id1".into());
        assert_eq!(p.name, "rtr");
        let back = Form::from_profile(&p, true, false);
        assert_eq!(
            (back.host.as_str(), back.username.as_str()),
            ("10.0.0.1", "admin")
        );
        assert!(back.password.stored && !back.passphrase.stored);
        assert_eq!(back.to_profile("id1".into()), p);
    }

    #[test]
    fn form_jumps_cannot_include_self() {
        let mut lib = Library::default();
        let a = filled().to_profile("a".into());
        let b = filled().to_profile("b".into());
        lib.upsert(a.clone());
        lib.upsert(b);
        lib.upsert(SessionProfile::local_default());
        let c: Vec<&str> = jump_candidates(&lib, Some("a"))
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(c, vec!["b"], "excludes itself and non-SSH sessions");
        let mut f = Form::from_profile(&a, false, false);
        f.jumps = vec!["a".into()];
        assert_eq!(f.validate(), Err("A session cannot be its own jump host."));
    }

    #[test]
    fn secret_field_edits() {
        let mut s = SecretField {
            stored: true,
            ..SecretField::default()
        };
        assert_eq!(s.edit(), SecretEdit::Keep);
        s.value = "new".into();
        assert_eq!(s.edit(), SecretEdit::Set("new".into()));
        s.clear = true;
        assert_eq!(s.edit(), SecretEdit::Clear);
    }

    #[test]
    fn editing_a_simulated_session_keeps_it_simulated() {
        let sim = SessionProfile {
            id: "s".into(),
            name: "edge".into(),
            folder: "Lab".into(),
            color: None,
            kind: SessionKind::Sim {
                flavor: facterm_core::profile::SimFlavor::Cisco,
                host: "10.20.0.1".into(),
                username: "netops".into(),
            },
            ..Default::default()
        };
        let mut f = Form::from_profile(&sim, false, false);
        f.name = "edge-renamed".into();
        assert_eq!(f.validate(), Ok(()));
        let back = f.to_profile("s".into());
        assert_eq!(back.kind, sim.kind);
        assert_eq!(back.name, "edge-renamed");
    }

    #[test]
    fn new_simulated_session_roundtrip() {
        let mut f = Form::new("Lab");
        f.kind = FormKind::Sim;
        f.sim_flavor = SimFlavor::Cisco;
        f.name = "lab-sw".into();
        f.host = " 10.20.0.9 ".into();
        assert_eq!(f.validate(), Ok(()), "address and user are optional");
        let p = f.to_profile("x".into());
        assert_eq!(
            p.kind,
            SessionKind::Sim {
                flavor: SimFlavor::Cisco,
                host: "10.20.0.9".into(),
                username: String::new()
            }
        );
        assert_eq!(
            Form::from_profile(&p, false, false).to_profile("x".into()),
            p
        );
    }

    #[test]
    fn editing_unsupported_keeps_it() {
        let p = SessionProfile {
            id: "u".into(),
            name: "rdp".into(),
            folder: "MobaXterm".into(),
            color: None,
            kind: SessionKind::Unsupported {
                kind_name: "RDP".into(),
                host: "10.2.2.2".into(),
                port: 3389,
                username: "bob".into(),
            },
            ..Default::default()
        };
        let mut f = Form::from_profile(&p, false, false);
        f.name = "rdp-renamed".into();
        f.folder = "Moved".into();
        assert_eq!(f.validate(), Ok(()));
        let back = f.to_profile("u".into());
        assert_eq!(back.kind, p.kind);
        assert_eq!(
            (back.name.as_str(), back.folder.as_str()),
            ("rdp-renamed", "Moved")
        );
    }

    #[test]
    fn telnet_form_roundtrip_and_validation() {
        let mut f = Form::new("");
        f.kind = FormKind::Telnet;
        f.name = "sw".into();
        assert_eq!(f.validate(), Err("Host is required."));
        f.host = "10.0.0.2".into();
        f.telnet_port = "70000".into();
        assert!(f.validate().unwrap_err().starts_with("Port"));
        f.telnet_port = "2323".into();
        f.newline = facterm_core::profile::Newline::CrNul;
        assert_eq!(f.validate(), Ok(()));
        let p = f.to_profile("t".into());
        let SessionKind::Telnet(t) = &p.kind else {
            panic!("{p:?}")
        };
        assert_eq!(
            (t.host.as_str(), t.port, t.newline),
            ("10.0.0.2", 2323, facterm_core::profile::Newline::CrNul)
        );
        assert_eq!(
            Form::from_profile(&p, false, false).to_profile("t".into()),
            p
        );
    }

    #[test]
    fn serial_form_roundtrip_and_validation() {
        let mut f = Form::new("");
        f.kind = FormKind::Serial;
        f.name = "console".into();
        f.serial_baud = "abc".into();
        assert!(f.validate().unwrap_err().contains("Speed"));
        f.serial_baud = "115200".into();
        assert_eq!(f.validate(), Ok(()), "port can be chosen at connect");
        f.serial.port = Some("/dev/ttyUSB0".into());
        f.serial.parity = facterm_core::profile::Parity::Even;
        let p = f.to_profile("s".into());
        let SessionKind::Serial(sp) = &p.kind else {
            panic!()
        };
        assert_eq!(
            (sp.baud, sp.port.as_deref()),
            (115_200, Some("/dev/ttyUSB0"))
        );
        assert_eq!(
            Form::from_profile(&p, false, false).to_profile("s".into()),
            p
        );
    }

    #[test]
    fn proxy_fields_validate_and_save() {
        let mut f = filled();
        f.proxy_kind = Some(facterm_core::profile::ProxyKind::Socks5);
        assert_eq!(f.validate(), Err("Proxy host is required."));
        f.proxy_host = "proxy".into();
        f.proxy_port = "1080".into();
        assert_eq!(f.validate(), Ok(()));
        let p = f.to_profile("x".into());
        assert_eq!(p.ssh().unwrap().proxy.as_ref().unwrap().port, 1080);
        f.proxy_kind = Some(facterm_core::profile::ProxyKind::Command);
        assert_eq!(f.validate(), Err("Proxy command is required."));
        f.proxy_command = "nc %host %port".into();
        assert_eq!(f.validate(), Ok(()));
        assert_eq!(
            Form::from_profile(&f.to_profile("x".into()), false, false).proxy_command,
            "nc %host %port"
        );
    }

    #[test]
    fn folder_is_normalized_on_save() {
        let mut f = filled();
        f.folder = " Prod / EU /".into();
        assert_eq!(f.to_profile("x".into()).folder, "Prod/EU");
    }
}
