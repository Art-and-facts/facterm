//! Default local shell per OS.
//!
//! - macOS / Linux: `$SHELL` if that file exists, else `/bin/zsh` on macOS and
//!   `/bin/bash` (then `/bin/sh`) on Linux. Started as a login shell (`-l`).
//! - Windows: PowerShell 7 (`pwsh.exe`) if on PATH, else Windows PowerShell.
//!   `COMSPEC` is never taken first (it is nearly always cmd.exe).

use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellSpec {
    pub program: String,
    pub args: Vec<String>,
}

impl ShellSpec {
    fn login(program: &str) -> ShellSpec {
        ShellSpec {
            program: program.to_string(),
            args: login_args(),
        }
    }
}

fn login_args() -> Vec<String> {
    if cfg!(windows) {
        Vec::new()
    } else {
        vec!["-l".to_string()]
    }
}

/// The platform default shell, reading the real environment.
pub fn default_shell() -> ShellSpec {
    default_shell_from(std::env::var("SHELL").ok(), &exists)
}

/// Testable core of [`default_shell`]. `env_shell` is `$SHELL` (ignored on
/// Windows); `exists` says whether a program path exists (Unix) or is on
/// PATH (Windows).
pub fn default_shell_from(env_shell: Option<String>, exists: &dyn Fn(&str) -> bool) -> ShellSpec {
    if cfg!(windows) {
        let _ = env_shell;
        let program = if exists("pwsh.exe") {
            "pwsh.exe"
        } else {
            "powershell.exe"
        };
        return ShellSpec {
            program: program.to_string(),
            args: vec!["-NoLogo".to_string()],
        };
    }
    if let Some(s) = env_shell.filter(|s| !s.trim().is_empty())
        && exists(&s)
    {
        return ShellSpec::login(&s);
    }
    if cfg!(target_os = "macos") {
        return ShellSpec::login("/bin/zsh");
    }
    if exists("/bin/bash") {
        ShellSpec::login("/bin/bash")
    } else {
        ShellSpec::login("/bin/sh")
    }
}

/// Shells offered in the session dialog.
pub fn available_shells() -> Vec<ShellSpec> {
    let mut out = vec![default_shell()];
    let candidates: &[&str] = if cfg!(windows) {
        &["pwsh.exe", "powershell.exe", "cmd.exe", "wsl.exe"]
    } else {
        &[
            "/bin/zsh",
            "/bin/bash",
            "/usr/bin/fish",
            "/opt/homebrew/bin/fish",
            "/bin/sh",
        ]
    };
    for c in candidates {
        if exists(c) && !out.iter().any(|s| s.program == *c) {
            let args = if cfg!(windows) {
                Vec::new()
            } else {
                login_args()
            };
            out.push(ShellSpec {
                program: c.to_string(),
                args,
            });
        }
    }
    out
}

fn exists(program: &str) -> bool {
    if cfg!(windows) {
        on_path(program)
    } else {
        Path::new(program).is_file()
    }
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
        .unwrap_or(false)
}
