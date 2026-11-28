//! Create / edit a saved session (baseline §9.9, plus jump hosts, keepalive
//! and legacy algorithms).

use crate::library::SecretEdit;
use crate::theme::Tokens;
use facterm_core::library::{Library, normalize_folder};
use facterm_core::profile::{SessionKind, SessionProfile, SshAuth, SshProfile, TagColor};
use facterm_core::secrets::StoreKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormKind {
    Ssh,
    Local,
}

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
    /// Kept as is for simulated sessions (not editable until they arrive).
    pub sim: Option<SessionKind>,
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
            sim: None,
        }
    }

    pub fn from_profile(p: &SessionProfile, has_password: bool, has_passphrase: bool) -> Form {
        let mut f = Form::new(&p.folder);
        f.id = Some(p.id.clone());
        f.name = p.name.clone();
        f.color = p.color;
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
            }
            SessionKind::Local { shell } => {
                f.kind = FormKind::Local;
                f.shell = shell.clone().unwrap_or_default();
            }
            SessionKind::Sim { host, username, .. } => {
                f.host = host.clone();
                f.username = username.clone();
                f.sim = Some(p.kind.clone());
            }
            // Edited properly once the dialog has their fields (task 7).
            SessionKind::Telnet(_) | SessionKind::Serial(_) => f.sim = Some(p.kind.clone()),
        }
        f.password.stored = has_password;
        f.passphrase.stored = has_passphrase;
        f
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.name.trim().is_empty() {
            return Err("Name is required.");
        }
        if self.kind == FormKind::Ssh && self.sim.is_none() {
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
        }
        Ok(())
    }

    /// The profile to save. Call [`Form::validate`] first.
    pub fn to_profile(&self, id: String) -> SessionProfile {
        let kind = match (&self.sim, self.kind) {
            (Some(sim), _) => sim.clone(),
            (None, kind) => match kind {
                FormKind::Ssh => SessionKind::Ssh(SshProfile {
                    host: self.host.trim().to_string(),
                    port: self.port.trim().parse().unwrap_or(22),
                    username: self.username.trim().to_string(),
                    auth: self.auth,
                    key_path: Some(self.key_path.trim().to_string()).filter(|k| !k.is_empty()),
                    jumps: self.jumps.clone(),
                    keepalive_secs: self.keepalive.trim().parse().unwrap_or(15),
                    legacy_algorithms: self.legacy,
                    proxy: None,
                }),
                FormKind::Local => SessionKind::Local {
                    shell: Some(self.shell.trim().to_string()).filter(|s| !s.is_empty()),
                },
            },
        };
        SessionProfile {
            id,
            name: self.name.trim().to_string(),
            folder: normalize_folder(&self.folder),
            color: self.color,
            kind,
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
                .add(egui::Button::new(egui::RichText::new("Clear").color(t.muted_fg)).frame(false))
                .on_hover_text("Forget the saved value")
                .clicked()
        {
            f.clear = true;
            f.value.clear();
        }
    });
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
        .backdrop_color(egui::Color32::from_black_alpha(128))
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(title);
            ui.add_space(6.0);
            if form.sim.is_some() {
                ui.label(
                    egui::RichText::new(
                        "SIMULATED · This imported device runs inside facterm in a later version. You can rename it, move it or change its colour now.",
                    )
                    .color(t.warning)
                    .size(11.0),
                );
            }
            ui.add_enabled_ui(form.sim.is_none(), |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut form.kind, FormKind::Ssh, "SSH");
                ui.selectable_value(&mut form.kind, FormKind::Local, "Local shell");
                ui.add_enabled(false, egui::Button::selectable(false, "Simulated"))
                    .on_disabled_hover_text("Arrives in a later version");
            });
            ui.label(
                egui::RichText::new(match form.kind {
                    FormKind::Ssh => "REAL · An SSH connection, with SFTP file browsing.",
                    FormKind::Local => "REAL · A shell on this computer.",
                })
                .color(t.muted_fg)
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
                        _ if form.sim.is_some() => {}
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
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut form.auth, SshAuth::Password, "Password");
                                ui.selectable_value(&mut form.auth, SshAuth::Key, "Key file");
                                ui.selectable_value(&mut form.auth, SshAuth::Agent, "SSH agent");
                            });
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
            if form.kind == FormKind::Ssh && form.sim.is_none() {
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
                            if ui.button("Browse…").clicked()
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
                            .color(t.muted_fg),
                        );
                    }
                }
                ui.add_space(6.0);
                ui.collapsing("Jump hosts, keep alive, legacy devices", |ui| {
                    ui.label(
                        egui::RichText::new("Connect through these saved SSH sessions, in order:")
                            .color(t.muted_fg)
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
                            if i > 0 && ui.small_button("↑").on_hover_text("Earlier").clicked() {
                                swap = Some((i - 1, i));
                            }
                            if i + 1 < form.jumps.len()
                                && ui.small_button("↓").on_hover_text("Later").clicked()
                            {
                                swap = Some((i, i + 1));
                            }
                            if ui.small_button("×").on_hover_text("Remove").clicked() {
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
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Colour");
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
                            egui::Stroke::new(1.5, t.primary),
                        );
                    }
                    if resp.clicked() {
                        form.color = Some(c);
                    }
                }
            });
            ui.add_space(8.0);
            if let Some(e) = form.error {
                ui.colored_label(t.destructive, e);
            }
            ui.label(
                egui::RichText::new(store_note(store))
                    .color(t.muted_fg)
                    .size(11.0),
            );
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                if ui.button("Save & connect").clicked() || enter {
                    out = Some(Outcome::Save { connect: true });
                }
                if ui.button("Save").clicked() {
                    out = Some(Outcome::Save { connect: false });
                }
                if ui.button("Cancel").clicked() {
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
        };
        let mut f = Form::from_profile(&sim, false, false);
        f.name = "edge-renamed".into();
        assert_eq!(f.validate(), Ok(()));
        let back = f.to_profile("s".into());
        assert_eq!(back.kind, sim.kind);
        assert_eq!(back.name, "edge-renamed");
    }

    #[test]
    fn folder_is_normalized_on_save() {
        let mut f = filled();
        f.folder = " Prod / EU /".into();
        assert_eq!(f.to_profile("x".into()).folder, "Prod/EU");
    }
}
