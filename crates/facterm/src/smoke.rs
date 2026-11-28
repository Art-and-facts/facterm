//! Debug-build smoke hooks for unattended visual checks:
//!
//! - `FACTERM_SMOKE_INPUT`: text typed into the first pane once it connects
//!   (a literal `\r` in the value becomes Enter).
//! - `FACTERM_SMOKE_SHOT=<file.png>`: after `FACTERM_SMOKE_DELAY` seconds
//!   (default 3), save a screenshot of the window and exit.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
