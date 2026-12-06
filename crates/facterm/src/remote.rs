//! Remote desktops: RDP through the system client, VNC in a facterm window
//! (optionally through an SSH tunnel), web sessions in the browser.

use crate::theme::Tokens;
use crate::ui::{icons, kit};
use facterm_core::profile::{ForwardKind, PortForward, RdpProfile, SessionProfile, VncProfile};
use facterm_rdesk::keysym;
use facterm_rdesk::rdp::{self, Launched, RdpClient};
use facterm_rdesk::vnc::{self, VncEvent, VncInput, VncOptions, VncSession, buttons};
use facterm_transports::ssh::conn::SshConnection;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Opens a URL with the system handler.
pub fn open_url(url: &str) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open {url}: {e}"))
}

struct RdpRun {
    name: String,
    launched: Launched,
    started: Instant,
    reported: bool,
}

enum VncState {
    Connecting,
    Live(VncSession),
    Failed(String),
}

pub struct VncView {
    pub id: u64,
    pub name: String,
    profile: VncProfile,
    password: Option<String>,
    state: Arc<Mutex<Option<Result<VncSession, String>>>>,
    live: VncState,
    texture: Option<egui::TextureHandle>,
    tex_size: [usize; 2],
    fit: bool,
    buttons: u8,
    mods: (bool, bool, bool, bool),
    /// SSH connection carrying the tunnel, kept alive with the viewer.
    tunnel: Option<Arc<SshConnection>>,
    bell_until: Option<Instant>,
}

pub struct Remote {
    rt: tokio::runtime::Handle,
    ctx: egui::Context,
    rdp: Vec<RdpRun>,
    pub vnc: Vec<VncView>,
    next: u64,
    clients: Option<Vec<RdpClient>>,
}

impl Remote {
    pub fn new(rt: tokio::runtime::Handle, ctx: egui::Context) -> Remote {
        Remote {
            rt,
            ctx,
            rdp: Vec::new(),
            vnc: Vec::new(),
            next: 1,
            clients: None,
        }
    }

    /// RDP clients installed on this computer (detected once).
    pub fn rdp_clients(&mut self) -> &[RdpClient] {
        self.clients.get_or_insert_with(rdp::detect_clients)
    }

    pub fn launch_rdp(
        &mut self,
        name: &str,
        p: &RdpProfile,
        password: Option<&str>,
    ) -> Result<String, String> {
        let client = self
            .rdp_clients()
            .first()
            .cloned()
            .ok_or_else(|| format!("No RDP client was found. {}", rdp::install_hint()))?;
        let launched = rdp::launch(p, password, &client)?;
        self.rdp.push(RdpRun {
            name: name.to_string(),
            launched,
            started: Instant::now(),
            reported: false,
        });
        Ok(format!("“{name}” opened in {}.", client.name))
    }

    /// Notices for RDP clients that stopped with an error soon after start.
    pub fn poll_rdp(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for r in &mut self.rdp {
            if r.reported {
                continue;
            }
            if let Some(st) = r.launched.exit_status() {
                r.reported = true;
                if !st.success() && r.started.elapsed() < Duration::from_secs(30) {
                    let tail = r.launched.output_tail();
                    let last: Vec<&str> = tail.lines().rev().take(4).collect();
                    out.push(format!(
                        "The RDP client for “{}” stopped ({st}). {}",
                        r.name,
                        last.into_iter().rev().collect::<Vec<_>>().join(" ")
                    ));
                }
            }
        }
        self.rdp.retain(|r| !r.reported);
        out
    }

    /// Opens a VNC viewer. `tunnel` carries the connection when the profile
    /// goes through SSH.
    pub fn open_vnc(
        &mut self,
        p: &SessionProfile,
        v: &VncProfile,
        password: Option<String>,
        tunnel: Option<Arc<SshConnection>>,
    ) {
        let id = self.next;
        self.next += 1;
        let mut view = VncView {
            id,
            name: p.name.clone(),
            profile: v.clone(),
            password,
            state: Default::default(),
            live: VncState::Connecting,
            texture: None,
            tex_size: [0, 0],
            fit: true,
            buttons: 0,
            mods: Default::default(),
            tunnel,
            bell_until: None,
        };
        self.start(&mut view);
        self.vnc.push(view);
    }

    fn start(&self, view: &mut VncView) {
        view.live = VncState::Connecting;
        view.texture = None;
        let slot = view.state.clone();
        *slot.lock() = None;
        let opts = VncOptions::from_profile(&view.profile, view.password.clone());
        let (host, port) = (view.profile.host.clone(), view.profile.port);
        let tunnel = view.tunnel.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let r = async {
                let (h, p) = match tunnel {
                    Some(conn) => {
                        // A local forward on a free loopback port.
                        let port_free = std::net::TcpListener::bind("127.0.0.1:0")
                            .and_then(|l| l.local_addr())
                            .map(|a| a.port())
                            .map_err(|e| e.to_string())?;
                        let tn = conn.tunnels();
                        let id = tn.0.start(PortForward {
                            kind: ForwardKind::Local,
                            bind_address: "127.0.0.1".into(),
                            bind_port: port_free,
                            dest_host: host.clone(),
                            dest_port: port,
                            auto_start: false,
                            label: "VNC".into(),
                        });
                        for _ in 0..100 {
                            let rows = tn.0.rows();
                            match rows.iter().find(|r| r.id == id).map(|r| r.state.clone()) {
                                Some(facterm_core::tunnel::TunnelState::Listening(_)) => break,
                                Some(facterm_core::tunnel::TunnelState::Failed(e)) => {
                                    return Err(format!("SSH tunnel: {e}"));
                                }
                                _ => tokio::time::sleep(Duration::from_millis(30)).await,
                            }
                        }
                        ("127.0.0.1".to_string(), port_free)
                    }
                    None => (host.clone(), port),
                };
                vnc::connect_tcp(&h, p, opts, Duration::from_secs(20))
                    .await
                    .map_err(|e| e.to_string())
            }
            .await;
            *slot.lock() = Some(r);
            ctx.request_repaint();
        });
    }

    /// Draws every viewer window.
    pub fn show(&mut self, ctx: &egui::Context, t: &Tokens) -> Vec<String> {
        let mut notes = Vec::new();
        let mut close = Vec::new();
        let mut restart = Vec::new();
        for view in &mut self.vnc {
            if let Some(r) = view.state.lock().take() {
                view.live = match r {
                    Ok(s) => VncState::Live(s),
                    Err(e) => VncState::Failed(e),
                };
            }
            let mut open = true;
            let mut again = false;
            egui::Window::new(format!("VNC · {}", view.name))
                .id(egui::Id::unique(("vnc", view.id)))
                .open(&mut open)
                .resizable(true)
                .default_size([1024.0, 700.0])
                .show(ctx, |ui| {
                    again = viewer_ui(ui, view, t, &mut notes);
                });
            if again {
                restart.push(view.id);
            }
            if !open {
                if let VncState::Live(s) = &view.live {
                    s.close();
                }
                close.push(view.id);
            }
        }
        for id in restart {
            if let Some(i) = self.vnc.iter().position(|v| v.id == id) {
                let mut v = std::mem::replace(
                    &mut self.vnc[i],
                    VncView {
                        id: 0,
                        name: String::new(),
                        profile: VncProfile::default(),
                        password: None,
                        state: Default::default(),
                        live: VncState::Connecting,
                        texture: None,
                        tex_size: [0, 0],
                        fit: true,
                        buttons: 0,
                        mods: Default::default(),
                        tunnel: None,
                        bell_until: None,
                    },
                );
                self.start(&mut v);
                self.vnc[i] = v;
            }
        }
        self.vnc.retain(|v| !close.contains(&v.id));
        notes
    }
}

fn named_key(k: egui::Key) -> Option<u32> {
    use egui::Key as K;
    Some(match k {
        K::Enter => keysym::RETURN,
        K::Backspace => keysym::BACKSPACE,
        K::Tab => keysym::TAB,
        K::Escape => keysym::ESCAPE,
        K::Delete => keysym::DELETE,
        K::Insert => keysym::INSERT,
        K::Home => keysym::HOME,
        K::End => keysym::END,
        K::PageUp => keysym::PAGE_UP,
        K::PageDown => keysym::PAGE_DOWN,
        K::ArrowLeft => keysym::LEFT,
        K::ArrowRight => keysym::RIGHT,
        K::ArrowUp => keysym::UP,
        K::ArrowDown => keysym::DOWN,
        K::F1 => keysym::function_key(1)?,
        K::F2 => keysym::function_key(2)?,
        K::F3 => keysym::function_key(3)?,
        K::F4 => keysym::function_key(4)?,
        K::F5 => keysym::function_key(5)?,
        K::F6 => keysym::function_key(6)?,
        K::F7 => keysym::function_key(7)?,
        K::F8 => keysym::function_key(8)?,
        K::F9 => keysym::function_key(9)?,
        K::F10 => keysym::function_key(10)?,
        K::F11 => keysym::function_key(11)?,
        K::F12 => keysym::function_key(12)?,
        _ => return None,
    })
}

/// The keysym for a letter or digit key pressed with Ctrl/Alt (egui sends
/// no text event then).
fn chord_char(k: egui::Key) -> Option<char> {
    let n = k.name();
    let mut c = n.chars();
    match (c.next(), c.next()) {
        (Some(ch), None) if ch.is_ascii_alphanumeric() => Some(ch.to_ascii_lowercase()),
        _ => None,
    }
}

/// Maps the image rect to framebuffer coordinates.
fn to_fb(pos: egui::Pos2, rect: egui::Rect, w: u16, h: u16) -> (u16, u16) {
    let x = ((pos.x - rect.left()) / rect.width() * f32::from(w))
        .clamp(0.0, f32::from(w.saturating_sub(1)));
    let y = ((pos.y - rect.top()) / rect.height() * f32::from(h))
        .clamp(0.0, f32::from(h.saturating_sub(1)));
    (x as u16, y as u16)
}

/// Returns true when the user asks to reconnect.
fn viewer_ui(ui: &mut egui::Ui, view: &mut VncView, t: &Tokens, notes: &mut Vec<String>) -> bool {
    let mut again = false;
    ui.horizontal(|ui| {
        let (txt, c) = match &view.live {
            VncState::Connecting => ("connecting", t.warning),
            VncState::Live(_) => ("connected", t.success),
            VncState::Failed(_) => ("failed", t.danger),
        };
        kit::chip(ui, txt, c);
        ui.label(
            egui::RichText::new(format!("{}:{}", view.profile.host, view.profile.port))
                .monospace()
                .color(t.text_dim),
        );
        if view.tunnel.is_some() {
            kit::chip(ui, "via SSH", t.text_dim);
        }
        if view.profile.view_only {
            kit::chip(ui, "view only", t.text_dim);
        }
        if view.bell_until.is_some_and(|b| Instant::now() < b) {
            ui.label(icons::rich(icons::BELL, 14.0).color(t.warning));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if kit::icon_button(ui, icons::REFRESH, "Reconnect", false, t).clicked() {
                again = true;
            }
            let fs = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
            if kit::icon_button(ui, icons::ARROWS_OUT, "Full screen", fs, t).clicked() {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
            }
            if kit::icon_button(ui, icons::GRID, "Fit to window / actual size", !view.fit, t)
                .clicked()
            {
                view.fit = !view.fit;
            }
            if let VncState::Live(s) = &view.live {
                if ui
                    .small_button("Ctrl+Alt+Del")
                    .on_hover_text("Send Ctrl+Alt+Delete")
                    .clicked()
                {
                    for (k, d) in [
                        (keysym::CONTROL_L, true),
                        (keysym::ALT_L, true),
                        (keysym::DELETE, true),
                        (keysym::DELETE, false),
                        (keysym::ALT_L, false),
                        (keysym::CONTROL_L, false),
                    ] {
                        s.send(VncInput::Key { keysym: k, down: d });
                    }
                }
                if ui
                    .small_button("Paste clipboard")
                    .on_hover_text("Send this computer's clipboard text to the remote clipboard")
                    .clicked()
                    && let Some(text) = arboard::Clipboard::new()
                        .ok()
                        .and_then(|mut c| c.get_text().ok())
                {
                    s.send(VncInput::Clipboard(text));
                }
            }
        });
    });
    let session = match &mut view.live {
        VncState::Connecting => {
            ui.centered_and_justified(|ui| ui.spinner());
            return again;
        }
        VncState::Failed(e) => {
            ui.add_space(20.0);
            ui.colored_label(t.danger, e.as_str());
            ui.add_space(8.0);
            if kit::primary_button(ui, "Try again", t).clicked() {
                again = true;
            }
            return again;
        }
        VncState::Live(s) => s,
    };
    // Server events.
    while let Ok(ev) = session.events.try_recv() {
        match ev {
            VncEvent::Clipboard(text) => ui.ctx().copy_text(text),
            VncEvent::Bell => view.bell_until = Some(Instant::now() + Duration::from_millis(800)),
            VncEvent::Closed(Some(e)) => {
                notes.push(format!("VNC “{}”: {e}", view.name));
                view.live = VncState::Failed(e);
                return again;
            }
            VncEvent::Closed(None) => {
                view.live = VncState::Failed("Disconnected.".into());
                return again;
            }
            VncEvent::Resized { .. } | VncEvent::Updated => {}
        }
    }
    // Upload changed pixels.
    let (w, h) = {
        let mut fb = session.framebuffer.lock();
        let (w, h) = (fb.width(), fb.height());
        let size = [usize::from(w), usize::from(h)];
        let dirty = fb.take_dirty();
        if w > 0 && h > 0 {
            if view.texture.is_none() || view.tex_size != size {
                let img = egui::ColorImage::from_rgba_unmultiplied(size, fb.pixels());
                view.texture = Some(ui.ctx().load_texture(
                    format!("vnc-{}", view.id),
                    img,
                    egui::TextureOptions::LINEAR,
                ));
                view.tex_size = size;
            } else if let Some(tex) = &mut view.texture {
                for r in dirty {
                    let (x, y, rw, rh) = (
                        usize::from(r.x),
                        usize::from(r.y),
                        usize::from(r.width),
                        usize::from(r.height),
                    );
                    if rw == 0 || rh == 0 || x + rw > size[0] || y + rh > size[1] {
                        continue;
                    }
                    let mut px = Vec::with_capacity(rw * rh * 4);
                    let src = fb.pixels();
                    for row in y..y + rh {
                        let start = (row * size[0] + x) * 4;
                        px.extend_from_slice(&src[start..start + rw * 4]);
                    }
                    tex.set_partial(
                        [x, y],
                        egui::ColorImage::from_rgba_unmultiplied([rw, rh], &px),
                        egui::TextureOptions::LINEAR,
                    );
                }
            }
        }
        (w, h)
    };
    let Some(tex) = &view.texture else {
        ui.spinner();
        return again;
    };
    let avail = ui.available_size();
    let img = egui::vec2(f32::from(w), f32::from(h));
    let size = if view.fit {
        let k = (avail.x / img.x).min(avail.y / img.y).max(0.05);
        img * k
    } else {
        img
    };
    let inner = egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
            ui.painter().image(
                tex.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            (rect, resp)
        })
        .inner;
    let (rect, resp) = inner;
    if resp.clicked() || resp.drag_started() {
        resp.request_focus();
    }
    let focused = resp.has_focus();
    if focused {
        // Keep Tab and arrows inside the viewer.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                resp.id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
    }
    // Pointer.
    let hover = ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p));
    if let Some(pos) = hover {
        let (x, y) = to_fb(pos, rect, w, h);
        let mut b = 0u8;
        ui.input(|i| {
            if i.pointer.primary_down() {
                b |= buttons::LEFT;
            }
            if i.pointer.middle_down() {
                b |= buttons::MIDDLE;
            }
            if i.pointer.secondary_down() {
                b |= buttons::RIGHT;
            }
        });
        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        if moved || b != view.buttons {
            session.send(VncInput::Pointer { x, y, buttons: b });
            view.buttons = b;
        }
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.5 {
            for e in VncInput::wheel(x, y, b, scroll > 0.0) {
                session.send(e);
            }
        }
    }
    // Keyboard.
    if focused {
        let events = ui.input(|i| i.events.clone());
        let m = ui.input(|i| i.modifiers);
        let now = (m.shift, m.ctrl, m.alt, m.mac_cmd);
        for (was, is, k) in [
            (view.mods.0, now.0, keysym::SHIFT_L),
            (view.mods.1, now.1, keysym::CONTROL_L),
            (view.mods.2, now.2, keysym::ALT_L),
            (view.mods.3, now.3, keysym::META_L),
        ] {
            if was != is {
                session.send(VncInput::Key {
                    keysym: k,
                    down: is,
                });
            }
        }
        view.mods = now;
        for e in events {
            match e {
                egui::Event::Text(s) if !(m.ctrl || m.alt) => {
                    for c in s.chars() {
                        let k = keysym::from_char(c);
                        session.send(VncInput::Key {
                            keysym: k,
                            down: true,
                        });
                        session.send(VncInput::Key {
                            keysym: k,
                            down: false,
                        });
                    }
                }
                egui::Event::Key { key, pressed, .. } => {
                    if let Some(k) = named_key(key) {
                        session.send(VncInput::Key {
                            keysym: k,
                            down: pressed,
                        });
                    } else if (m.ctrl || m.alt)
                        && let Some(c) = chord_char(key)
                    {
                        session.send(VncInput::Key {
                            keysym: keysym::from_char(c),
                            down: pressed,
                        });
                    }
                }
                egui::Event::Paste(s) => session.send_text(&s),
                _ => {}
            }
        }
    } else if view.mods != (false, false, false, false) {
        // Focus left with modifiers held: release them remotely.
        for k in [
            keysym::SHIFT_L,
            keysym::CONTROL_L,
            keysym::ALT_L,
            keysym::META_L,
        ] {
            session.send(VncInput::Key {
                keysym: k,
                down: false,
            });
        }
        view.mods = Default::default();
    }
    ui.ctx().request_repaint_after(Duration::from_millis(16));
    again
}

trait SendText {
    fn send_text(&self, s: &str);
}

impl SendText for VncSession {
    fn send_text(&self, s: &str) {
        for c in s.chars() {
            let k = keysym::from_char(c);
            self.send(VncInput::Key {
                keysym: k,
                down: true,
            });
            self.send(VncInput::Key {
                keysym: k,
                down: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_maps_into_the_framebuffer() {
        let r = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(200.0, 100.0));
        assert_eq!(to_fb(egui::pos2(10.0, 10.0), r, 800, 400), (0, 0));
        assert_eq!(to_fb(egui::pos2(110.0, 60.0), r, 800, 400), (400, 200));
        assert_eq!(to_fb(egui::pos2(500.0, 500.0), r, 800, 400), (799, 399));
    }

    #[test]
    fn keys_map_to_keysyms() {
        assert_eq!(named_key(egui::Key::Enter), Some(keysym::RETURN));
        assert_eq!(named_key(egui::Key::F5), keysym::function_key(5));
        assert_eq!(chord_char(egui::Key::C), Some('c'));
        assert_eq!(chord_char(egui::Key::Enter), None);
    }
}
