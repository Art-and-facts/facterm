//! Debug-build smoke hooks for unattended visual checks:
//!
//! - `FACTERM_SMOKE_INPUT`: text typed into the first pane once it connects
//!   (a literal `\r` in the value becomes Enter).
//! - `FACTERM_SMOKE_SHOT=<file.png>`: after `FACTERM_SMOKE_DELAY` seconds
//!   (default 3), save a screenshot of the window and exit.
//! - `FACTERM_SMOKE_VIEW=home|home-list|settings[:<section>]|session:<kind>|tool:<name>|tftp|palette|overview|inbox|ai|about-panel`:
//!   open that screen first.
//! - `FACTERM_SMOKE_THEME=light|dark`: force the theme.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A screen to open for a screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Home,
    HomeList,
    Settings(crate::ui::settings::Section),
    Session(crate::ui::session_dialog::FormKind),
    Tftp,
    Tool(crate::shortcuts::Tool),
    Palette,
    Overview,
    Inbox,
    Ai,
    /// The native About panel, opened through facterm → About facterm.
    AboutPanel,
}

pub fn parse_view(s: &str) -> Option<View> {
    use crate::shortcuts::Tool as T;
    use crate::ui::session_dialog::FormKind as K;
    use crate::ui::settings::Section as S;
    let (head, arg) = match s.split_once(':') {
        Some((h, a)) => (h, Some(a)),
        None => (s, None),
    };
    Some(match (head, arg) {
        ("home", None) => View::Home,
        ("home-list", None) => View::HomeList,
        ("tftp", None) => View::Tftp,
        ("palette", None) => View::Palette,
        ("overview", None) => View::Overview,
        ("inbox", None) => View::Inbox,
        ("tool", Some(a)) => View::Tool(match a {
            "tunnels" => T::Tunnels,
            "nettools" => T::NetTools,
            "monitoring" => T::Monitoring,
            "automation" => T::Automation,
            "backups" => T::Backups,
            "import" => T::Import,
            "security" => T::Security,
            _ => return None,
        }),
        ("ai", None) => View::Ai,
        ("about-panel", None) => View::AboutPanel,
        ("settings", None) => View::Settings(S::General),
        ("settings", Some(a)) => View::Settings(match a {
            "general" => S::General,
            "appearance" => S::Appearance,
            "terminal" => S::Terminal,
            "ssh" => S::Ssh,
            "logging" => S::Logging,
            "ai" => S::Ai,
            "agent" => S::Agent,
            "keyboard" => S::Keyboard,
            "import" => S::Import,
            _ => return None,
        }),
        ("session", Some(a)) => View::Session(match a {
            "ssh" => K::Ssh,
            "telnet" => K::Telnet,
            "serial" => K::Serial,
            "local" => K::Local,
            "sim" => K::Sim,
            _ => return None,
        }),
        _ => return None,
    })
}

pub struct Smoke {
    pub input: Option<String>,
    /// `FACTERM_SMOKE_AI=<question>`: open the AI panel and ask this once
    /// the first pane is live and its input was typed.
    pub ai: Option<String>,
    /// `FACTERM_SMOKE_SCAN=<seconds>`: run Quick scan on the first pane
    /// this long after it connects.
    pub scan: Option<Instant>,
    /// `FACTERM_SMOKE_OPEN=<name>`: open the saved session with this name.
    pub open: Option<String>,
    /// `FACTERM_SMOKE_SPLITS=n`: open a local tab split n times.
    pub layout: Option<usize>,
    /// `FACTERM_SMOKE_TABS=n`: open n local tabs.
    pub tabs: Option<usize>,
    /// `FACTERM_SMOKE_MULTI=1`: turn MultiExec on.
    pub multi: bool,
    pub view: Option<View>,
    pub theme: Option<crate::settings::ThemePref>,
    /// `FACTERM_SMOKE_SIZE=WxH`: resize the window on the first frame.
    size: Option<(f32, f32)>,
    shot: Option<(PathBuf, Instant)>,
}

impl Smoke {
    pub fn from_env() -> Smoke {
        if !cfg!(debug_assertions) {
            return Smoke {
                input: None,
                ai: None,
                scan: None,
                open: None,
                layout: None,
                tabs: None,
                multi: false,
                view: None,
                theme: None,
                size: None,
                shot: None,
            };
        }
        let delay = std::env::var("FACTERM_SMOKE_DELAY")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(3.0);
        Smoke {
            ai: std::env::var("FACTERM_SMOKE_AI").ok(),
            scan: std::env::var("FACTERM_SMOKE_SCAN")
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .map(|d| Instant::now() + Duration::from_secs_f64(d)),
            open: std::env::var("FACTERM_SMOKE_OPEN").ok(),
            layout: std::env::var("FACTERM_SMOKE_SPLITS")
                .ok()
                .and_then(|s| s.parse().ok()),
            multi: std::env::var("FACTERM_SMOKE_MULTI").is_ok_and(|v| v == "1"),
            view: std::env::var("FACTERM_SMOKE_VIEW")
                .ok()
                .and_then(|v| parse_view(&v)),
            theme: match std::env::var("FACTERM_SMOKE_THEME").ok().as_deref() {
                Some("light") => Some(crate::settings::ThemePref::Light),
                Some("dark") => Some(crate::settings::ThemePref::Dark),
                _ => None,
            },
            tabs: std::env::var("FACTERM_SMOKE_TABS")
                .ok()
                .and_then(|s| s.parse().ok()),
            size: std::env::var("FACTERM_SMOKE_SIZE").ok().and_then(|s| {
                let (w, h) = s.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            }),
            input: std::env::var("FACTERM_SMOKE_INPUT")
                .ok()
                .map(|s| s.replace("\\r", "\r")),
            shot: std::env::var_os("FACTERM_SMOKE_SHOT").map(|p| {
                (
                    PathBuf::from(p),
                    Instant::now() + Duration::from_secs_f64(delay),
                )
            }),
        }
    }

    /// Call once per frame.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if let Some((w, h)) = self.size.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
        }
        let Some((_, at)) = &self.shot else { return };
        if Instant::now() < *at {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        let (path, _) = self.shot.take().expect("checked above");
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
            egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
                match write_png(&path, &img) {
                    Ok(()) => eprintln!("smoke: wrote {}", path.display()),
                    Err(e) => eprintln!("smoke: screenshot failed: {e}"),
                }
                std::process::exit(0);
            }),
        ));
    }
}

pub fn write_png(path: &std::path::Path, img: &egui::ColorImage) -> anyhow::Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, img.size[0] as u32, img.size[1] as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header()?;
    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
    w.write_image_data(&bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::session_dialog::FormKind;
    use crate::ui::settings::Section;

    #[test]
    fn parse_view_variants() {
        assert_eq!(parse_view("home"), Some(View::Home));
        assert_eq!(parse_view("home-list"), Some(View::HomeList));
        assert_eq!(
            parse_view("settings"),
            Some(View::Settings(Section::General))
        );
        assert_eq!(
            parse_view("settings:agent"),
            Some(View::Settings(Section::Agent))
        );
        assert_eq!(
            parse_view("settings:ssh"),
            Some(View::Settings(Section::Ssh))
        );
        assert_eq!(
            parse_view("session:ssh"),
            Some(View::Session(FormKind::Ssh))
        );
        assert_eq!(
            parse_view("session:serial"),
            Some(View::Session(FormKind::Serial))
        );
        assert_eq!(parse_view("tftp"), Some(View::Tftp));
        assert_eq!(parse_view("palette"), Some(View::Palette));
        assert_eq!(parse_view("overview"), Some(View::Overview));
        assert_eq!(
            parse_view("tool:tunnels"),
            Some(View::Tool(crate::shortcuts::Tool::Tunnels))
        );
        assert_eq!(parse_view("tool:nope"), None);
        assert_eq!(parse_view("ai"), Some(View::Ai));
        assert_eq!(parse_view("about-panel"), Some(View::AboutPanel));
        assert_eq!(parse_view("settings:nope"), None);
        assert_eq!(parse_view("garbage"), None);
        assert_eq!(parse_view(""), None);
    }
}
