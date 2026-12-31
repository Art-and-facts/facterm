//! Create / edit a saved session (baseline §9.9, plus jump hosts, keepalive
//! and legacy algorithms).

use crate::library::SecretEdit;
use crate::theme::{RADIUS_S, Tokens};
use crate::ui::dialogs::{field_style, menu_style, on_card, pick, sheet};
use crate::ui::kit::{BODY, META};
use crate::ui::settings::{elided, name_field, number};
use crate::ui::tool_parts::{LABEL, check, error, field, form_row, help, plural, text_area};
use crate::ui::{icons, kit};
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

/// A row with one text field that takes the rest of the width.
fn text_row(ui: &mut egui::Ui, label: &str, edit: egui::TextEdit, t: &Tokens) -> egui::Response {
    form_row(ui, label, |ui| {
        let w = ui.available_width();
        let r = field(ui, edit, w, t);
        name_field(&r, label);
        r
    })
}

/// A line of help under the controls of a row.
fn note(ui: &mut egui::Ui, text: &str, t: &Tokens) {
    ui.scope(|ui| {
        // As high as its text, not as a control.
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal(|ui| {
            ui.add_space(LABEL + ui.spacing().item_spacing.x);
            help(ui, text, t);
        });
    });
}

fn mono(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).font(egui::TextStyle::Monospace)
}

/// Host and port on one row.
fn host_row(ui: &mut egui::Ui, host: &mut String, port: &mut String, t: &Tokens) {
    form_row(ui, "Host", |ui| {
        let w = ui.available_width() - 110.0;
        name_field(&field(ui, mono(host).hint_text("10.0.0.1"), w, t), "Host");
        kit::field_label(ui, "Port", 30.0);
        let w = ui.available_width();
        name_field(&field(ui, mono(port), w, t), "Port");
    });
}

fn keepalive_row(ui: &mut egui::Ui, secs: &mut String, t: &Tokens) {
    form_row(ui, "Keep alive every", |ui| {
        name_field(
            &field(ui, egui::TextEdit::singleline(secs), 56.0, t),
            "Keep alive every",
        );
        ui.label(egui::RichText::new("seconds, 0 turns it off").color(t.text_dim));
    });
}

fn secret_row(ui: &mut egui::Ui, label: &str, empty: &str, f: &mut SecretField, t: &Tokens) {
    form_row(ui, label, |ui| {
        let saved = f.stored && !f.clear;
        let hint = if saved {
            "•••••• (saved)"
        } else {
            empty
        };
        let w = ui.available_width() - if saved { 68.0 } else { 0.0 };
        let edit = egui::TextEdit::singleline(&mut f.value).password(true);
        let r = field(ui, edit.hint_text(hint), w, t);
        name_field(&r, label);
        if r.changed() {
            f.clear = false;
        }
        if saved
            && kit::secondary_button(ui, "Clear", t)
                .on_hover_text("Forget the saved value")
                .clicked()
        {
            f.clear = true;
            f.value.clear();
        }
    });
}

/// A titled part of the form that opens on a click. `summary` says what is
/// set inside while it is closed.
fn fold(
    ui: &mut egui::Ui,
    title: &str,
    summary: &str,
    t: &Tokens,
    add: impl FnOnce(&mut egui::Ui),
) {
    let id = ui.make_persistent_id(("fold", title));
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let (r, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, state.is_open(), title)
    });
    if resp.clicked() {
        state.toggle(ui);
    }
    if resp.hovered() || resp.has_focus() {
        let plate = r.expand2(egui::vec2(8.0, 0.0));
        ui.painter()
            .rect_filled(plate, RADIUS_S, t.selected().gamma_multiply(0.6));
    }
    let caret = if state.is_open() {
        icons::CARET_DOWN
    } else {
        icons::CARET_RIGHT
    };
    let mid = r.center().y;
    icons::paint(
        ui.painter(),
        egui::pos2(r.left() + 6.0, mid),
        caret,
        12.0,
        t.text_dim,
    );
    let name = ui.painter().text(
        egui::pos2(r.left() + 20.0, mid),
        egui::Align2::LEFT_CENTER,
        title,
        kit::medium(BODY),
        t.text,
    );
    if !state.is_open() && !summary.is_empty() {
        let left = name.right() + 16.0;
        let font = egui::FontId::proportional(META);
        let g = elided(ui, summary, font, t.text_dim, r.right() - left);
        let at = egui::pos2(r.right() - g.size().x, mid - g.size().y / 2.0);
        ui.painter().galley(at, g, t.text_dim);
    }
    state.show_body_unindented(ui, |ui| {
        add(ui);
        ui.add_space(6.0);
    });
}

/// Edits a list of SSH port forwards in place.
fn forwards_editor(ui: &mut egui::Ui, list: &mut Vec<PortForward>, t: &Tokens) {
    help(
        ui,
        "Local: a port here reaches a host through the server. Remote: a port on the server reaches a host through this computer. Dynamic: a SOCKS proxy here.",
        t,
    );
    let mut remove = None;
    for (i, fw) in list.iter_mut().enumerate() {
        ui.push_id(("fw", i), |ui| {
            ui.horizontal(|ui| {
                let kinds = [
                    (ForwardKind::Local, "Local"),
                    (ForwardKind::Remote, "Remote"),
                    (ForwardKind::Dynamic, "Dynamic"),
                ];
                let shown = kinds.iter().find(|k| k.0 == fw.kind).map_or("", |k| k.1);
                pick(ui, "Direction", 84.0, shown, &mut fw.kind, kinds, t);
                field(
                    ui,
                    mono(&mut fw.bind_address).hint_text("127.0.0.1"),
                    104.0,
                    t,
                )
                .on_hover_text("Listen address (empty: this computer only)");
                let port = egui::DragValue::new(&mut fw.bind_port);
                number(ui, port, 0.0..=65535.0, "Listen port").on_hover_text("Listen port");
                if fw.kind != ForwardKind::Dynamic {
                    ui.label(egui::RichText::new("to").color(t.text_dim));
                    let host = mono(&mut fw.dest_host).hint_text("host");
                    name_field(&field(ui, host, 130.0, t), "Destination host");
                    let port = egui::DragValue::new(&mut fw.dest_port);
                    number(ui, port, 0.0..=65535.0, "Destination port")
                        .on_hover_text("Destination port");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::icon_button(ui, icons::TRASH, "Remove", false, t).clicked() {
                        remove = Some(i);
                    }
                });
            });
            ui.horizontal(|ui| {
                let label = egui::TextEdit::singleline(&mut fw.label);
                field(ui, label.hint_text("label (optional)"), 200.0, t);
                check(ui, &mut fw.auto_start, "Start with the session", t);
            });
            if let Some(e) = fw.validate().first() {
                ui.label(
                    egui::RichText::new(e.to_string())
                        .size(META)
                        .color(t.warning),
                );
            }
            kit::card_line(ui, t);
        });
    }
    if let Some(i) = remove {
        list.remove(i);
    }
    if kit::secondary_button_icon(ui, icons::PLUS, "Add forward", t).clicked() {
        list.push(PortForward::default());
    }
}

/// The saved SSH sessions to connect through, in order.
fn jumps_editor(ui: &mut egui::Ui, form: &mut Form, lib: &Library, t: &Tokens) {
    help(ui, "Connect through these saved SSH sessions, in order.", t);
    let mut remove = None;
    let mut swap = None;
    let last = form.jumps.len().saturating_sub(1);
    for (i, j) in form.jumps.iter().enumerate() {
        ui.horizontal(|ui| {
            let name = lib.get(j).map_or("(deleted session)", |p| p.name.as_str());
            let w = ui.available_width() - 100.0;
            let text = format!("{}. {name}", i + 1);
            let g = elided(ui, &text, egui::FontId::proportional(BODY), t.text, w);
            ui.label(g);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut button = |icon, tip, enabled| {
                    kit::icon_button_sized(ui, icon, tip, false, enabled, 26.0, t).clicked()
                };
                if button(icons::X, "Remove", true) {
                    remove = Some(i);
                }
                if button(icons::CARET_DOWN, "Later", i < last) {
                    swap = Some((i, i + 1));
                }
                if button(icons::CARET_UP, "Earlier", i > 0) {
                    swap = Some((i - 1, i));
                }
            });
        });
    }
    if let Some((a, b)) = swap {
        form.jumps.swap(a, b);
    }
    if let Some(i) = remove {
        form.jumps.remove(i);
    }
    egui::ComboBox::from_id_salt("add-jump")
        .selected_text("Add jump host…")
        .width(200.0)
        .show_ui(ui, |ui| {
            menu_style(ui, t);
            let candidates = jump_candidates(lib, form.id.as_deref());
            if candidates.is_empty() {
                ui.label("Save another SSH session first.");
            }
            for c in candidates {
                if !form.jumps.contains(&c.id) && ui.selectable_label(false, &c.name).clicked() {
                    form.jumps.push(c.id.clone());
                }
            }
        });
}

fn proxy_editor(ui: &mut egui::Ui, form: &mut Form, t: &Tokens) {
    kit::segmented(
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
            let hint = "nc -X 5 -x proxy:1080 %host %port";
            text_row(
                ui,
                "Command",
                mono(&mut form.proxy_command).hint_text(hint),
                t,
            );
            note(
                ui,
                "%host, %port and %user are replaced. Runs with sh (cmd on Windows).",
                t,
            );
        }
        Some(_) => {
            host_row(ui, &mut form.proxy_host, &mut form.proxy_port, t);
            let user = egui::TextEdit::singleline(&mut form.proxy_user).hint_text("optional");
            text_row(ui, "Username", user, t);
            secret_row(ui, "Password", "optional", &mut form.proxy_password, t);
        }
    }
}

/// A dot per tag colour, the first one for none.
fn tag_colors(ui: &mut egui::Ui, value: &mut Option<TagColor>, t: &Tokens) {
    ui.spacing_mut().item_spacing.x = 2.0;
    for c in std::iter::once(None).chain(TagColor::ALL.map(Some)) {
        let on = *value == c;
        let label = c.map_or("No colour".to_string(), |c| format!("{c:?}"));
        let (r, resp) = ui.allocate_exact_size(egui::Vec2::splat(26.0), egui::Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &label));
        let line = egui::Stroke::new(1.0, t.text_dim);
        match c {
            Some(c) => {
                let [red, green, blue] = c.rgb();
                let fill = egui::Color32::from_rgb(red, green, blue);
                ui.painter().circle_filled(r.center(), 7.0, fill);
            }
            None => {
                ui.painter().circle_stroke(r.center(), 6.5, line);
                let d = egui::vec2(4.5, -4.5);
                ui.painter()
                    .line_segment([r.center() - d, r.center() + d], line);
            }
        }
        if on || resp.has_focus() {
            ui.painter()
                .circle_stroke(r.center(), 10.5, egui::Stroke::new(1.5, t.accent));
        }
        if resp.on_hover_text(label).clicked() {
            *value = c;
        }
    }
}

fn find_ports() -> Vec<String> {
    facterm_transports::serial::list_ports()
        .into_iter()
        .map(|p| p.name)
        .collect()
}

/// The fields of the chosen connection type.
fn connection(ui: &mut egui::Ui, form: &mut Form, lib: &Library, store: StoreKind, t: &Tokens) {
    match form.kind {
        FormKind::Sim => {
            form_row(ui, "Device", |ui| {
                kit::segmented(
                    ui,
                    &mut form.sim_flavor,
                    &[
                        (SimFlavor::Linux, None, "Linux server"),
                        (SimFlavor::Cisco, None, "Cisco IOS"),
                    ],
                    t,
                );
            });
            let hint = "10.20.0.11 (shown inside the device)";
            text_row(ui, "Address", mono(&mut form.host).hint_text(hint), t);
            if form.sim_flavor == SimFlavor::Linux {
                let user = egui::TextEdit::singleline(&mut form.username).hint_text("admin");
                text_row(ui, "Username", user, t);
            }
        }
        FormKind::Ssh => {
            host_row(ui, &mut form.host, &mut form.port, t);
            let user = egui::TextEdit::singleline(&mut form.username).hint_text("admin");
            text_row(ui, "Username", user, t);
            form_row(ui, "Authentication", |ui| {
                kit::segmented(
                    ui,
                    &mut form.auth,
                    &[
                        (SshAuth::Password, None, "Password"),
                        (SshAuth::Key, None, "Key file"),
                        (SshAuth::Agent, None, "SSH agent"),
                    ],
                    t,
                );
            });
            match form.auth {
                SshAuth::Password => {
                    let empty = "leave empty to type it in the terminal";
                    secret_row(ui, "Password", empty, &mut form.password, t);
                    note(ui, store_note(store), t);
                }
                SshAuth::Key => {
                    form_row(ui, "Key file", |ui| {
                        let w = ui.available_width() - 36.0;
                        let edit = mono(&mut form.key_path).hint_text("~/.ssh/id_ed25519");
                        // The text field always works, even where no native
                        // file dialog exists (e.g. Linux without a desktop portal).
                        name_field(&field(ui, edit, w, t), "Key file");
                        if kit::icon_button(ui, icons::FOLDER_SIMPLE, "Browse…", false, t).clicked()
                            && let Some(p) = rfd::FileDialog::new()
                                .set_title("Choose a private key")
                                .pick_file()
                        {
                            form.key_path = p.to_string_lossy().into_owned();
                        }
                    });
                    let empty = "leave empty to type it when needed";
                    secret_row(ui, "Passphrase", empty, &mut form.passphrase, t);
                    note(ui, store_note(store), t);
                }
                SshAuth::Agent => note(
                    ui,
                    if cfg!(windows) {
                        "Uses the keys in the OpenSSH agent service or Pageant."
                    } else {
                        "Uses the keys loaded in your running SSH agent (SSH_AUTH_SOCK)."
                    },
                    t,
                ),
            }
        }
        FormKind::Telnet => {
            host_row(ui, &mut form.host, &mut form.telnet_port, t);
            form_row(ui, "Return sends", |ui| {
                kit::segmented(
                    ui,
                    &mut form.newline,
                    &[
                        (Newline::CrLf, None, "CR LF"),
                        (Newline::CrNul, None, "CR NUL"),
                    ],
                    t,
                );
            });
            keepalive_row(ui, &mut form.telnet_keepalive, t);
        }
        FormKind::Serial => serial(ui, form, t),
        FormKind::Rdp | FormKind::Vnc => {
            let rdp = form.kind == FormKind::Rdp;
            let (port, user) = if rdp {
                (&mut form.rdp_port, "Administrator")
            } else {
                (&mut form.vnc_port, "optional")
            };
            host_row(ui, &mut form.host, port, t);
            let edit = egui::TextEdit::singleline(&mut form.username).hint_text(user);
            text_row(ui, "Username", edit, t);
            let empty = "leave empty to be asked when connecting";
            secret_row(ui, "Password", empty, &mut form.password, t);
            note(ui, store_note(store), t);
            if rdp {
                rdp_options(ui, &mut form.rdp, t);
            } else {
                form_row(ui, "Options", |ui| {
                    check(ui, &mut form.vnc.view_only, "View only", t);
                    check(ui, &mut form.vnc.shared, "Shared session", t);
                });
                form_row(ui, "Through SSH", |ui| {
                    let direct = "Direct connection";
                    let tunnel = form.vnc.ssh_tunnel.as_deref().and_then(|id| lib.get(id));
                    let shown = tunnel.map_or(direct, |p| p.name.as_str());
                    let w = ui.available_width();
                    let sessions = jump_candidates(lib, form.id.as_deref());
                    let options = std::iter::once((None, direct)).chain(
                        sessions
                            .iter()
                            .map(|c| (Some(c.id.clone()), c.name.as_str())),
                    );
                    pick(
                        ui,
                        "Through SSH",
                        w,
                        shown,
                        &mut form.vnc.ssh_tunnel,
                        options,
                        t,
                    );
                });
            }
        }
        FormKind::Web => {
            text_row(
                ui,
                "Address",
                mono(&mut form.url).hint_text("https://10.0.0.1/"),
                t,
            );
        }
        FormKind::Local => {
            let hint = "leave empty for your default shell";
            text_row(ui, "Shell", mono(&mut form.shell).hint_text(hint), t);
        }
    }
}

fn rdp_options(ui: &mut egui::Ui, rdp: &mut RdpProfile, t: &Tokens) {
    let domain = egui::TextEdit::singleline(&mut rdp.domain).hint_text("optional");
    text_row(ui, "Domain", domain, t);
    let gateway = mono(&mut rdp.gateway).hint_text("RD Gateway host (optional)");
    text_row(ui, "Gateway", gateway, t);
    form_row(ui, "Display", |ui| {
        check(ui, &mut rdp.fullscreen, "Full screen", t);
        let mut fixed = rdp.width.is_some();
        if check(ui, &mut fixed, "Fixed size", t).changed() {
            rdp.width = fixed.then_some(1600);
            rdp.height = fixed.then_some(900);
        }
        if let (Some(w), Some(h)) = (&mut rdp.width, &mut rdp.height) {
            number(ui, egui::DragValue::new(w), 640.0..=7680.0, "Width");
            ui.label("×");
            number(ui, egui::DragValue::new(h), 480.0..=4320.0, "Height");
        }
    });
    form_row(ui, "Share", |ui| {
        check(ui, &mut rdp.clipboard, "Clipboard", t);
        check(ui, &mut rdp.drives, "Drives", t);
        check(ui, &mut rdp.audio, "Audio", t);
    });
    form_row(ui, "", |ui| {
        check(ui, &mut rdp.admin, "Admin session", t);
    });
}

fn serial(ui: &mut egui::Ui, form: &mut Form, t: &Tokens) {
    form_row(ui, "Port", |ui| {
        const ASK: &str = "Choose when connecting";
        let shown = form.serial.port.clone();
        let w = ui.available_width() - 36.0;
        let options = std::iter::once((None, ASK))
            .chain(form.ports.iter().map(|p| (Some(p.clone()), p.as_str())));
        pick(
            ui,
            "Serial port",
            w,
            shown.as_deref().unwrap_or(ASK),
            &mut form.serial.port,
            options,
            t,
        );
        if kit::icon_button(ui, icons::REFRESH, "Look for ports again", false, t).clicked() {
            form.ports = find_ports();
        }
    });
    form_row(ui, "Speed", |ui| {
        let shown = form.serial_baud.clone();
        let options = BAUDS.iter().map(|b| (b.to_string(), b.to_string()));
        pick(
            ui,
            "Speed",
            120.0,
            &shown,
            &mut form.serial_baud,
            options,
            t,
        );
        ui.label(egui::RichText::new("or").color(t.text_dim));
        let r = field(ui, mono(&mut form.serial_baud), 90.0, t).on_hover_text("Any other speed");
        name_field(&r, "Any other speed");
        ui.label(egui::RichText::new("bits per second").color(t.text_dim));
    });
    form_row(ui, "Data bits", |ui| {
        kit::segmented(
            ui,
            &mut form.serial.data_bits,
            &[
                (5u8, None, "5"),
                (6, None, "6"),
                (7, None, "7"),
                (8, None, "8"),
            ],
            t,
        );
        ui.add_space(12.0);
        kit::field_label(ui, "Stop bits", 60.0);
        kit::segmented(
            ui,
            &mut form.serial.stop_bits,
            &[(1u8, None, "1"), (2, None, "2")],
            t,
        );
    });
    form_row(ui, "Parity", |ui| {
        kit::segmented(
            ui,
            &mut form.serial.parity,
            &[
                (Parity::None, None, "None"),
                (Parity::Odd, None, "Odd"),
                (Parity::Even, None, "Even"),
            ],
            t,
        );
    });
    form_row(ui, "Flow control", |ui| {
        kit::segmented(
            ui,
            &mut form.serial.flow,
            &[
                (Flow::None, None, "None"),
                (Flow::XonXoff, None, "XON/XOFF"),
                (Flow::RtsCts, None, "RTS/CTS"),
            ],
            t,
        );
    });
}

/// What the closed "Jump hosts and options" part holds.
fn options_summary(form: &Form) -> String {
    let mut parts = Vec::new();
    if !form.jumps.is_empty() {
        parts.push(plural(form.jumps.len(), "jump host"));
    }
    for (on, name) in [
        (form.legacy, "legacy algorithms"),
        (form.agent_forwarding, "agent forwarding"),
        (form.compression, "compression"),
    ] {
        if on {
            parts.push(name.to_string());
        }
    }
    parts.join(", ")
}

/// The parts most sessions never need. True while the notes have the
/// keyboard, where Enter is a new line.
fn more(ui: &mut egui::Ui, form: &mut Form, lib: &Library, t: &Tokens) -> bool {
    let known = form.keep.is_none();
    if known && form.kind == FormKind::Ssh {
        let summary = options_summary(form);
        fold(ui, "Jump hosts and options", &summary, t, |ui| {
            jumps_editor(ui, form, lib, t);
            keepalive_row(ui, &mut form.keepalive, t);
            check(
                ui,
                &mut form.legacy,
                "Allow legacy algorithms (SHA-1, CBC)",
                t,
            )
            .on_hover_text("Only for old devices. Weaker security.");
            check(ui, &mut form.agent_forwarding, "Forward the SSH agent", t)
                .on_hover_text("The server can use your agent's keys while you are connected. Only for hosts you trust.");
            check(ui, &mut form.compression, "Compression (zlib)", t);
        });
        kit::card_line(ui, t);
        let summary = match form.forwards.len() {
            0 => String::new(),
            n => plural(n, "forward"),
        };
        fold(ui, "Port forwarding", &summary, t, |ui| {
            forwards_editor(ui, &mut form.forwards, t);
        });
        kit::card_line(ui, t);
    }
    if known && matches!(form.kind, FormKind::Ssh | FormKind::Telnet) {
        let summary = match form.proxy_kind {
            None => String::new(),
            Some(ProxyKind::Command) => form.proxy_command.clone(),
            Some(_) => format!("{}:{}", form.proxy_host, form.proxy_port),
        };
        fold(ui, "Proxy", &summary, t, |ui| proxy_editor(ui, form, t));
        kit::card_line(ui, t);
    }
    let mut writing = false;
    let summary = form.notes.lines().next().unwrap_or("").to_string();
    fold(ui, "Notes", &summary, t, |ui| {
        let edit = egui::TextEdit::multiline(&mut form.notes)
            .desired_rows(3)
            .hint_text("Description, rack, contract…");
        writing = text_area(ui, edit, t).has_focus();
    });
    writing
}

/// Draw the dialog; returns what the user chose this frame.
pub fn show(
    ctx: &egui::Context,
    form: &mut Form,
    lib: &Library,
    store: StoreKind,
    t: &Tokens,
) -> Option<Outcome> {
    let t = &on_card(t);
    let mut out = None;
    // Enter in a field saves; on a button or a list it is that control's.
    let enter_saves = ctx.text_edit_focused() || ctx.memory(|m| m.focused().is_none());
    let title = if form.id.is_some() {
        "Edit session"
    } else {
        "New session"
    };
    let room = ctx.content_rect().size() - egui::vec2(32.0, 32.0);
    // The scroll bar of the form has its own gutter in the right margin.
    const GUTTER: f32 = 10.0;
    let margin = egui::Margin {
        right: 20 - GUTTER as i8,
        ..egui::Margin::same(20)
    };
    let modal = sheet("session-dialog", margin, t).show(ctx, |ui| {
        ui.set_width(f32::min(580.0, room.x - 42.0));
        field_style(ui, t);
        kit::title(ui, title);
        ui.add_space(4.0);
        let mut writing = false;
        // The title and the buttons stay in view; the form scrolls.
        egui::ScrollArea::vertical()
            .max_height((room.y - 170.0).max(120.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width() - GUTTER);
                match &form.keep {
                    Some(SessionKind::Unsupported { kind_name, .. }) => help(
                        ui,
                        &format!(
                            "facterm cannot open this imported {kind_name} session. You can rename it, move it or change its colour."
                        ),
                        t,
                    ),
                    Some(_) => {}
                    None => kind_picker(ui, form, t),
                }
                ui.add_space(8.0);
                let part = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
                    kit::card(ui, t, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        ui.add_space(4.0);
                        add(ui);
                    });
                    ui.add_space(8.0);
                };
                part(ui, &mut |ui| {
                    let edit = egui::TextEdit::singleline(&mut form.name);
                    let name = text_row(ui, "Name", edit.hint_text("core-router-1"), t);
                    if ui.memory(|m| m.focused().is_none()) {
                        name.request_focus();
                    }
                    let edit = egui::TextEdit::singleline(&mut form.folder);
                    text_row(ui, "Folder", edit.hint_text("Production/EU (optional)"), t);
                    form_row(ui, "Colour", |ui| tag_colors(ui, &mut form.color, t));
                });
                if form.keep.is_none() {
                    part(ui, &mut |ui| connection(ui, form, lib, store, t));
                }
                kit::card(ui, t, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    form_row(ui, "Log to file", |ui| {
                        kit::segmented(
                            ui,
                            &mut form.log,
                            &[
                                (None, None, "As in Settings"),
                                (Some(true), None, "Always"),
                                (Some(false), None, "Never"),
                            ],
                            t,
                        );
                    });
                    kit::card_line(ui, t);
                    writing = more(ui, form, lib, t);
                });
            });
        if let Some(e) = form.error {
            ui.add_space(4.0);
            error(ui, e, t);
        }
        ui.add_space(8.0);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 30.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.add_space(GUTTER - ui.spacing().item_spacing.x);
                let enter = enter_saves
                    && !writing
                    && !egui::Popup::is_any_open(ui.ctx())
                    && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                if kit::primary_button(ui, "Save and connect", t).clicked() || enter {
                    out = Some(Outcome::Save { connect: true });
                }
                if kit::secondary_button(ui, "Save", t).clicked() {
                    out = Some(Outcome::Save { connect: false });
                }
                if kit::secondary_button(ui, "Cancel", t).clicked() {
                    out = Some(Outcome::Cancel);
                }
            },
        );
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

/// The connection types, and what the chosen one is.
fn kind_picker(ui: &mut egui::Ui, form: &mut Form, t: &Tokens) {
    let changed = kit::segmented(
        ui,
        &mut form.kind,
        &[
            (FormKind::Ssh, None, "SSH"),
            (FormKind::Telnet, None, "Telnet"),
            (FormKind::Serial, None, "Serial"),
            (FormKind::Local, None, "Local shell"),
            (FormKind::Sim, None, "Simulated"),
            (FormKind::Rdp, None, "RDP"),
            (FormKind::Vnc, None, "VNC"),
            (FormKind::Web, None, "Web"),
        ],
        t,
    );
    if changed && form.kind == FormKind::Serial && form.ports.is_empty() {
        form.ports = find_ports();
    }
    help(
        ui,
        match form.kind {
            FormKind::Ssh => "An SSH connection, with SFTP file browsing.",
            FormKind::Telnet => "A Telnet connection. Nothing is encrypted, passwords included.",
            FormKind::Serial => "A serial console, on a USB or built-in port.",
            FormKind::Local => "A shell on this computer.",
            FormKind::Sim => "A practice device inside facterm. Nothing is sent over the network.",
            FormKind::Rdp => "Remote Desktop, opened with the system's RDP client.",
            FormKind::Vnc => "A VNC (RFB) remote desktop, shown inside facterm.",
            FormKind::Web => "A web page, such as a device's admin pages, opened in your browser.",
        },
        t,
    );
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
