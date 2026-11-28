use facterm_core::files::{CdStyle, cd_command, format_size, join, mode_string, parent};

#[test]
fn mode_string_examples() {
    assert_eq!(mode_string(0o755, true, false), "drwxr-xr-x");
    assert_eq!(mode_string(0o644, false, true), "lrw-r--r--");
    assert_eq!(mode_string(0o100600, false, false), "-rw-------");
}

#[test]
fn format_size_examples() {
    assert_eq!(format_size(0), "0 B");
    assert_eq!(format_size(1023), "1023 B");
    assert_eq!(format_size(1024), "1.0 KB");
    assert_eq!(format_size(1536), "1.5 KB");
    assert_eq!(format_size(150 * 1024 * 1024), "150 MB");
    assert_eq!(format_size(5 * 1024u64.pow(4)), "5.0 TB");
}

#[test]
fn cd_command_quotes() {
    assert_eq!(
        cd_command("/tmp/it's here", CdStyle::Posix),
        "cd -- '/tmp/it'\\''s here'\r"
    );
    assert_eq!(
        cd_command(r"C:\Program Files", CdStyle::Cmd),
        "cd /d \"C:\\Program Files\"\r"
    );
    assert_eq!(
        cd_command(r"C:\it's", CdStyle::PowerShell),
        "Set-Location -LiteralPath 'C:\\it''s'\r"
    );
}

#[test]
fn join_and_parent() {
    assert_eq!(join('/', "/a", "b"), "/a/b");
    assert_eq!(join('/', "/", "b"), "/b");
    assert_eq!(join('\\', r"C:\", "x"), r"C:\x");
    assert_eq!(parent('/', "/a/b"), "/a");
    assert_eq!(parent('/', "/a/b/"), "/a");
    assert_eq!(parent('/', "/a"), "/");
    assert_eq!(parent('/', "/"), "/");
    assert_eq!(parent('\\', r"C:\a"), r"C:\");
    assert_eq!(parent('\\', r"C:\"), r"C:\");
}
