//! `cargo run -p facterm-core --example redact_file -- <file>`: print a file
//! redacted, to check what would be sent to an AI provider.
fn main() {
    let path = std::env::args().nth(1).expect("file");
    let text = std::fs::read_to_string(path).expect("read");
    print!("{}", facterm_core::redact::redact(&text));
}
