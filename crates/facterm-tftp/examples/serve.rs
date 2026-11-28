//! `cargo run -p facterm-tftp --example serve -- <root> <addr>`: a standalone
//! TFTP server for manual checks with real clients.
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().unwrap_or_else(|| ".".into());
    let bind = args.next().unwrap_or_else(|| "127.0.0.1:6969".into());
    let h = facterm_tftp::ServerConfig {
        root: root.into(),
        bind: bind.parse().expect("address"),
        allow_write: true,
    }
    .start()
    .await
    .expect("start");
    eprintln!("serving on {}", h.local_addr());
    let mut ev = h.events();
    while let Ok(e) = ev.recv().await {
        if e.state != facterm_tftp::TftpState::Active {
            eprintln!(
                "{} {} {} bytes: {:?}",
                if e.write { "PUT" } else { "GET" },
                e.file,
                e.bytes,
                e.state
            );
        }
    }
}
