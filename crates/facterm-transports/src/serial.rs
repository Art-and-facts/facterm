//! Serial console sessions (`serialport` on blocking threads, like the PTY).

use facterm_core::library::natural_cmp;
use facterm_core::profile::{Flow, Parity};
use facterm_core::transport::{ConnState, Control, Event, TermSize, Transport};
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    pub name: String,
    pub description: String,
}

/// Sort rank: USB adapters first, `/dev/cu.*` before `/dev/tty.*` on macOS.
pub fn port_rank(name: &str) -> u8 {
    let n = name.trim_start_matches("/dev/");
    if n.starts_with("cu.") || n.starts_with("ttyUSB") || n.to_ascii_uppercase().starts_with("COM")
    {
        0
    } else if n.starts_with("ttyACM") {
        1
    } else if n.starts_with("tty.") {
        2
    } else if n.starts_with("ttyS") {
        4
    } else {
        3
    }
}

pub fn sort_ports(v: &mut [PortInfo]) {
    v.sort_by(|a, b| {
        port_rank(&a.name)
            .cmp(&port_rank(&b.name))
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
}

/// Serial ports on this machine, best candidates first.
pub fn list_ports() -> Vec<PortInfo> {
    let mut v: Vec<PortInfo> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| PortInfo {
            description: match &p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    [u.manufacturer.clone(), u.product.clone()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ")
                }
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                serialport::SerialPortType::PciPort => "built-in".into(),
                serialport::SerialPortType::Unknown => String::new(),
            },
            name: p.port_name,
        })
        .collect();
    sort_ports(&mut v);
    v
}

/// A readable reason a port did not open.
pub fn open_error_message(port: &str, err: &serialport::Error) -> String {
    use serialport::ErrorKind as K;
    let permission = matches!(err.kind(), K::Io(std::io::ErrorKind::PermissionDenied))
        || err.to_string().to_lowercase().contains("permission denied");
    if permission {
        return if cfg!(target_os = "linux") {
            format!(
                "Permission denied opening {port}. Add yourself to the serial group and log in again: sudo usermod -aG dialout $USER (on Arch: uucp)."
            )
        } else {
            format!("Permission denied opening {port}.")
        };
    }
    match err.kind() {
        K::NoDevice | K::Io(std::io::ErrorKind::NotFound) => {
            format!("Serial port {port} was not found. Is the adapter plugged in?")
        }
        K::Io(std::io::ErrorKind::ResourceBusy) => {
            format!("Serial port {port} is in use by another program.")
        }
        _ => format!("Could not open serial port {port}: {err}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialConfig {
    pub port: String,
    pub baud: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: Parity,
    pub flow: Flow,
}

pub struct SerialTransport {
    cfg: SerialConfig,
    /// An already-open port (tests use one end of a pty pair).
    port: Option<Box<dyn serialport::SerialPort>>,
}

impl SerialTransport {
    pub fn new(cfg: SerialConfig) -> SerialTransport {
        SerialTransport { cfg, port: None }
    }

    /// Run on a port that is already open (named `cfg.port` in messages).
    pub fn with_port(cfg: SerialConfig, port: Box<dyn serialport::SerialPort>) -> SerialTransport {
        SerialTransport {
            cfg,
            port: Some(port),
        }
    }
}

fn open(cfg: &SerialConfig) -> Result<Box<dyn serialport::SerialPort>, String> {
    let data_bits = match cfg.data_bits {
        5 => serialport::DataBits::Five,
        6 => serialport::DataBits::Six,
        7 => serialport::DataBits::Seven,
        _ => serialport::DataBits::Eight,
    };
    let parity = match cfg.parity {
        Parity::None => serialport::Parity::None,
        Parity::Odd => serialport::Parity::Odd,
        Parity::Even => serialport::Parity::Even,
        Parity::Mark | Parity::Space => {
            return Err(
                "Mark and Space parity are not supported on this system; use None, Odd or Even."
                    .into(),
            );
        }
    };
    serialport::new(&cfg.port, cfg.baud)
        .data_bits(data_bits)
        .stop_bits(if cfg.stop_bits == 2 {
            serialport::StopBits::Two
        } else {
            serialport::StopBits::One
        })
        .parity(parity)
        .flow_control(match cfg.flow {
            Flow::None => serialport::FlowControl::None,
            Flow::XonXoff => serialport::FlowControl::Software,
            Flow::RtsCts => serialport::FlowControl::Hardware,
        })
        .timeout(Duration::from_millis(100))
        .open()
        .map_err(|e| open_error_message(&cfg.port, &e))
}

enum Write_ {
    Data(Vec<u8>),
    Break,
}

#[async_trait::async_trait]
impl Transport for SerialTransport {
    async fn run(
        self: Box<Self>,
        _size: TermSize,
        mut ctl: mpsc::UnboundedReceiver<Control>,
        ev: mpsc::Sender<Event>,
    ) {
        let SerialTransport {
            cfg,
            port: preopened,
        } = *self;
        let _ = ev.send(Event::State(ConnState::Connecting)).await;
        let cfg2 = cfg.clone();
        let opened = match preopened {
            Some(p) => Ok(p),
            None => tokio::task::spawn_blocking(move || open(&cfg2))
                .await
                .unwrap_or_else(|e| Err(e.to_string())),
        };
        let port = match opened {
            Ok(p) => p,
            Err(e) => {
                let _ = ev
                    .send(Event::Output(
                        format!("\x1b[31m{e}\x1b[0m\r\n").into_bytes(),
                    ))
                    .await;
                let _ = ev.send(Event::Exited { error: Some(e) }).await;
                return;
            }
        };
        let mut reader = match port.try_clone() {
            Ok(r) => r,
            Err(e) => {
                let e = format!("Could not use serial port {}: {e}", cfg.port);
                let _ = ev.send(Event::Exited { error: Some(e) }).await;
                return;
            }
        };
        let _ = ev
            .send(Event::Output(
                format!(
                    "\x1b[2mConnected to {} at {} {}{}{}\x1b[0m\r\n",
                    cfg.port,
                    cfg.baud,
                    cfg.data_bits,
                    match cfg.parity {
                        Parity::None => 'N',
                        Parity::Odd => 'O',
                        Parity::Even => 'E',
                        Parity::Mark => 'M',
                        Parity::Space => 'S',
                    },
                    cfg.stop_bits
                )
                .into_bytes(),
            ))
            .await;
        let _ = ev.send(Event::State(ConnState::Connected)).await;

        let stop = Arc::new(AtomicBool::new(false));
        let (gone_tx, mut gone_rx) = oneshot::channel::<String>();
        {
            let (stop, ev, name) = (stop.clone(), ev.clone(), cfg.port.clone());
            std::thread::Builder::new()
                .name("serial-read".into())
                .spawn(move || {
                    let mut buf = vec![0u8; 16 * 1024];
                    let why = loop {
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        match reader.read(&mut buf) {
                            Ok(0) => break format!("Serial port {name} disconnected."),
                            Ok(n) => {
                                if ev.blocking_send(Event::Output(buf[..n].to_vec())).is_err() {
                                    return;
                                }
                            }
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    std::io::ErrorKind::TimedOut
                                        | std::io::ErrorKind::WouldBlock
                                        | std::io::ErrorKind::Interrupted
                                ) => {}
                            Err(e) => break format!("Serial port {name} disconnected ({e})."),
                        }
                    };
                    let _ = gone_tx.send(why);
                })
                .expect("spawn serial reader");
        }
        let (wtx, wrx) = std::sync::mpsc::sync_channel::<Write_>(256);
        {
            let mut port = port;
            std::thread::Builder::new()
                .name("serial-write".into())
                .spawn(move || {
                    while let Ok(w) = wrx.recv() {
                        match w {
                            Write_::Data(b) => {
                                if port.write_all(&b).and_then(|_| port.flush()).is_err() {
                                    return;
                                }
                            }
                            Write_::Break => {
                                let _ = port.set_break();
                                std::thread::sleep(Duration::from_millis(250));
                                let _ = port.clear_break();
                            }
                        }
                    }
                })
                .expect("spawn serial writer");
        }
        let error = loop {
            tokio::select! {
                why = &mut gone_rx => break Some(why.unwrap_or_else(|_| "Serial port closed.".into())),
                msg = ctl.recv() => match msg {
                    Some(Control::Input(b)) => { let _ = wtx.try_send(Write_::Data(b)); }
                    Some(Control::Break) => { let _ = wtx.try_send(Write_::Break); }
                    Some(Control::Resize(_)) => {}
                    Some(Control::Close) | None => break None,
                },
            }
        };
        stop.store(true, Ordering::SeqCst);
        drop(wtx);
        if let Some(e) = &error {
            let _ = ev
                .send(Event::Output(
                    format!("\r\n\x1b[31m{e}\x1b[0m\r\n").into_bytes(),
                ))
                .await;
        }
        let _ = ev.send(Event::Exited { error }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(n: &str) -> PortInfo {
        PortInfo {
            name: n.into(),
            description: String::new(),
        }
    }

    #[test]
    fn rank_orders_cu_before_tty_and_usb_first() {
        let mut v = vec![
            p("/dev/tty.usbserial-1"),
            p("/dev/ttyS0"),
            p("/dev/cu.usbserial-1"),
            p("/dev/ttyACM0"),
            p("/dev/ttyUSB10"),
            p("/dev/ttyUSB2"),
        ];
        sort_ports(&mut v);
        let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "/dev/cu.usbserial-1",
                "/dev/ttyUSB2",
                "/dev/ttyUSB10",
                "/dev/ttyACM0",
                "/dev/tty.usbserial-1",
                "/dev/ttyS0"
            ]
        );
        let mut w = vec![p("COM10"), p("COM3")];
        sort_ports(&mut w);
        assert_eq!(w[0].name, "COM3");
    }

    #[test]
    fn permission_message_mentions_dialout_on_linux() {
        let e = serialport::Error::new(
            serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied),
            "Permission denied",
        );
        let m = open_error_message("/dev/ttyUSB0", &e);
        assert!(m.starts_with("Permission denied opening /dev/ttyUSB0"));
        assert_eq!(m.contains("dialout"), cfg!(target_os = "linux"));
    }

    #[test]
    fn missing_port_message() {
        let e = serialport::Error::new(serialport::ErrorKind::NoDevice, "no such device");
        assert!(open_error_message("COM9", &e).contains("not found"));
    }
}
