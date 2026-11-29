#[cfg(unix)]
use facterm_transports::shell::ShellSpec;
use facterm_transports::shell::default_shell_from;

#[cfg(unix)]
#[test]
fn shell_env_wins() {
    let s = default_shell_from(Some("/usr/bin/fish".into()), &|_| true);
    assert_eq!(
        s,
        ShellSpec {
            program: "/usr/bin/fish".into(),
            args: vec!["-l".into()]
        }
    );
}

#[cfg(target_os = "macos")]
#[test]
fn mac_falls_back_to_zsh() {
    let s = default_shell_from(None, &|_| true);
    assert_eq!(s.program, "/bin/zsh");
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn linux_falls_back_to_bash_then_sh() {
    assert_eq!(
        default_shell_from(None, &|p| p == "/bin/bash").program,
        "/bin/bash"
    );
    assert_eq!(default_shell_from(None, &|_| false).program, "/bin/sh");
}

#[cfg(unix)]
#[test]
fn empty_shell_env_is_ignored() {
    let s = default_shell_from(Some(String::new()), &|_| true);
    assert_ne!(s.program, "");
}

#[cfg(windows)]
#[test]
fn windows_prefers_pwsh_then_powershell() {
    assert_eq!(
        default_shell_from(None, &|p| p == "pwsh.exe").program,
        "pwsh.exe"
    );
    assert_eq!(
        default_shell_from(None, &|_| false).program,
        "powershell.exe"
    );
    // COMSPEC is never consulted first: passing it as the env value is ignored on Windows.
    assert_eq!(
        default_shell_from(Some("cmd.exe".into()), &|_| false).program,
        "powershell.exe"
    );
}
