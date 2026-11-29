//! Serial transport over a pseudo-terminal pair (Unix). On Windows there is no
//! virtual pair without extra drivers, so these tests print a skip notice.

#[cfg(windows)]
#[test]
fn serial_pair_tests_skipped_on_windows() {
    eprintln!("NOTICE: serial pty-pair tests are Unix-only (no virtual COM pair on CI)");
}

#[cfg(unix)]
mod unix {
    use facterm_core::profile::{Flow, Parity};
    use facterm_core::transport::{Control, Event, TermSize, Transport};
    use facterm_transports::serial::{SerialConfig, SerialTransport};
    use serialport::{SerialPort, TTYPort};
    use std::io::{Read, Write};
    use std::time::Duration;
    use tokio::sync::mpsc;

    fn cfg(port: String) -> SerialConfig {
        SerialConfig {
            port,
            baud: 115_200,
            data_bits: 8,
            stop_bits: 1,
            parity: Parity::None,
            flow: Flow::None,
        }
    }

    struct Run {
        ctl: mpsc::UnboundedSender<Control>,
        ev: mpsc::Receiver<Event>,
        seen: Vec<u8>,
    }

    fn start(c: SerialConfig) -> Run {
        run(Box::new(SerialTransport::new(c)))
    }

    fn start_on(c: SerialConfig, port: TTYPort) -> Run {
        let mut port = port;
        port.set_timeout(Duration::from_millis(100)).unwrap();
        run(Box::new(SerialTransport::with_port(c, Box::new(port))))
    }

    fn run(t: Box<dyn Transport>) -> Run {
        let (ctl, rx) = mpsc::unbounded_channel();
        let (tx, ev) = mpsc::channel(64);
        tokio::spawn(t.run(TermSize::default(), rx, tx));
        Run {
            ctl,
            ev,
            seen: Vec::new(),
        }
    }

    impl Run {
        async fn until(&mut self, f: impl Fn(&Event, &[u8]) -> bool) -> Event {
            let end = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                let e = tokio::time::timeout_at(end, self.ev.recv())
                    .await
                    .unwrap_or_else(|_| {
                        panic!("timeout; seen {:?}", String::from_utf8_lossy(&self.seen))
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "events ended; seen {:?}",
                            String::from_utf8_lossy(&self.seen)
                        )
                    });
                if let Event::Exited { error: Some(m) } = &e {
                    eprintln!("exited: {m}");
                }
                if let Event::Output(b) = &e {
                    self.seen.extend_from_slice(b);
                }
                if f(&e, &self.seen) {
                    return e;
                }
            }
        }
    }

    /// (master, slave, slave name). macOS will not reopen a pty slave by
    /// name as a serial port (ENOTTY), so the transport gets the open slave.
    fn pair() -> (TTYPort, TTYPort, String) {
        let (master, slave) = TTYPort::pair().expect("pty pair");
        let name = slave.name().expect("slave name");
        (master, slave, name)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn serial_roundtrip_over_pty_pair() {
        let (mut master, slave, name) = pair();
        master.set_timeout(Duration::from_secs(5)).unwrap();
        let mut r = start_on(cfg(name.clone()), slave);
        r.until(|e, _| {
            matches!(
                e,
                Event::State(facterm_core::transport::ConnState::Connected)
            )
        })
        .await;
        master.write_all(b"Router>").unwrap();
        r.until(|_, s| s.windows(7).any(|w| w == b"Router>")).await;
        r.ctl.send(Control::Input(b"show ver\r".to_vec())).unwrap();
        let mut got = vec![0u8; 9];
        master.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"show ver\r");
        assert!(
            String::from_utf8_lossy(&r.seen)
                .contains(&format!("Connected to {name} at 115200 8N1"))
        );
        r.ctl.send(Control::Close).unwrap();
        r.until(|e, _| matches!(e, Event::Exited { error: None }))
            .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn break_does_not_disturb_the_session() {
        let (mut master, slave, name) = pair();
        master.set_timeout(Duration::from_secs(5)).unwrap();
        let mut r = start_on(cfg(name), slave);
        r.until(|e, _| {
            matches!(
                e,
                Event::State(facterm_core::transport::ConnState::Connected)
            )
        })
        .await;
        r.ctl.send(Control::Break).unwrap();
        r.ctl.send(Control::Input(b"x".to_vec())).unwrap();
        let mut got = [0u8; 1];
        master.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"x");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unplug_reports_disconnected() {
        let (master, slave, name) = pair();
        let mut r = start_on(cfg(name.clone()), slave);
        r.until(|e, _| {
            matches!(
                e,
                Event::State(facterm_core::transport::ConnState::Connected)
            )
        })
        .await;
        let t0 = std::time::Instant::now();
        drop(master);
        let e = r.until(|e, _| matches!(e, Event::Exited { .. })).await;
        let Event::Exited { error: Some(msg) } = e else {
            panic!("{e:?}")
        };
        assert!(msg.contains("disconnected"), "{msg}");
        assert!(t0.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_port_is_clear_error() {
        let mut r = start(cfg("/dev/definitely-not-a-port".into()));
        let e = r.until(|e, _| matches!(e, Event::Exited { .. })).await;
        let Event::Exited { error: Some(msg) } = e else {
            panic!("{e:?}")
        };
        assert!(msg.contains("/dev/definitely-not-a-port"), "{msg}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn mark_parity_is_reported_unsupported() {
        let mut c = cfg("/dev/null-port".into());
        c.parity = Parity::Mark;
        let mut r = start(c);
        let e = r.until(|e, _| matches!(e, Event::Exited { .. })).await;
        let Event::Exited { error: Some(msg) } = e else {
            panic!("{e:?}")
        };
        assert!(msg.contains("not supported"), "{msg}");
    }
}
