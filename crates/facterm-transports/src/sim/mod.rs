//! Simulated devices (a Linux box and a Cisco IOS switch) for practice and
//! demos. They never touch the network.

pub mod cisco;
pub mod clock;
pub mod editor;
pub mod linux;
pub mod transport;
pub mod vfs;

pub use transport::{SimFs, SimTransport};

use std::sync::Arc;
use std::time::Duration;

/// One VFS per simulated profile, shared by the shell and the explorer.
pub type SharedVfs = Arc<parking_lot::Mutex<vfs::Vfs>>;

pub enum Tick {
    /// Output, and the job keeps running.
    More(String),
    /// Final output; the job is over.
    Done(String),
}

/// A command that prints over time (ping, traceroute, tail -f).
pub trait Job: Send {
    fn interval(&self) -> Duration;
    fn tick(&mut self) -> Tick;
    /// Ctrl+C: what to print before the prompt (e.g. ping statistics).
    fn interrupt(&mut self) -> String;
}

/// The result of running a line. `output` uses plain `\n`.
#[derive(Default)]
pub struct Run {
    pub output: String,
    /// A job to drive; when it ends, call [`Interpreter::resume`].
    pub job: Option<Box<dyn Job>>,
    /// The session ends after `output`.
    pub exit: bool,
}

/// What a simulated device provides.
pub trait Interpreter: Send {
    fn banner(&self) -> String;
    /// May contain SGR colours.
    fn prompt(&self) -> String;
    fn run(&mut self, line: &str) -> Run;
    /// Continue a line after its job ended (e.g. `ping -c1 x && ls`).
    fn resume(&mut self) -> Run {
        Run::default()
    }
    /// Ctrl+C: drop whatever was left of the line.
    fn interrupt(&mut self) {}
    /// Completion for the text before the cursor: (char start of the word,
    /// candidates).
    fn complete(&self, line: &str) -> (usize, Vec<String>);
    fn set_size(&mut self, _cols: usize) {}
    fn vfs(&self) -> Option<SharedVfs> {
        None
    }
}

/// FNV-1a, for deterministic per-host variety.
pub(crate) fn hash(s: &str) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for ch in s.encode_utf16() {
        h = (h ^ u32::from(ch)).wrapping_mul(16_777_619);
    }
    h
}

/// `\x1b[<code>m<s>\x1b[0m`.
pub(crate) fn sgr(code: &str, s: &str) -> String {
    format!("\x1b[{code}m{s}\x1b[0m")
}
