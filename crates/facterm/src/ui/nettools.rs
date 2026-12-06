//! Network toolkit window: one target, one tool at a time, output streamed
//! as it arrives, export as text or JSON. Backends live in `facterm-net`;
//! nothing here scans networks.

use crate::theme::Tokens;
use crate::ui::{icons, kit};
use facterm_net::Report;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetTool {
    Ping,
    Traceroute,
    Dns,
    Reverse,
    Whois,
    Tcp,
    Tls,
    Http,
    Mtu,
    Interfaces,
    Routes,
    Neighbors,
    Subnet,
}

const TOOLS: &[(NetTool, &str)] = &[
    (NetTool::Ping, "Ping"),
    (NetTool::Traceroute, "Traceroute"),
    (NetTool::Dns, "DNS lookup"),
    (NetTool::Reverse, "Reverse DNS"),
    (NetTool::Whois, "Whois"),
    (NetTool::Tcp, "TCP port test"),
    (NetTool::Tls, "TLS / certificate"),
    (NetTool::Http, "HTTP analysis"),
    (NetTool::Mtu, "Path MTU"),
    (NetTool::Interfaces, "Interfaces"),
    (NetTool::Routes, "Routing table"),
    (NetTool::Neighbors, "ARP / NDP"),
    (NetTool::Subnet, "Subnet calculator"),
];

#[derive(Default)]
struct Output {
    lines: Vec<String>,
    text: String,
    json: String,
    error: Option<String>,
    done: bool,
}

pub struct NetToolsUi {
    tool: NetTool,
    target: String,
    port: u16,
    qtype: usize,
    server: String,
    ipv6: bool,
    count: u32,
    out: Arc<Mutex<Output>>,
    running: Option<tokio::task::JoinHandle<()>>,
}

impl Default for NetToolsUi {
    fn default() -> Self {
        NetToolsUi {
            tool: NetTool::Ping,
            target: String::new(),
            port: 443,
            qtype: 0,
            server: String::new(),
            ipv6: false,
            count: 4,
            out: Default::default(),
            running: None,
        }
    }
}

const QTYPES: &[(&str, facterm_net::dns::RecordType)] = {
    use facterm_net::dns::RecordType as R;
    &[
        ("A", R::A),
        ("AAAA", R::Aaaa),
        ("MX", R::Mx),
        ("NS", R::Ns),
        ("TXT", R::Txt),
        ("CNAME", R::Cname),
        ("SOA", R::Soa),
        ("SRV", R::Srv),
        ("CAA", R::Caa),
        ("PTR", R::Ptr),
    ]
};

fn finish<T: Report + serde::Serialize>(out: &Mutex<Output>, r: facterm_net::Result<T>) {
    let mut o = out.lock();
    match r {
        Ok(v) => {
            o.text = v.to_text();
            o.json = serde_json::to_string_pretty(&v).unwrap_or_default();
        }
        Err(e) => o.error = Some(e.to_string()),
    }
    o.done = true;
}

fn finish_json<T: serde::Serialize>(out: &Mutex<Output>, r: facterm_net::Result<T>) {
    let mut o = out.lock();
    match r {
        Ok(v) => {
            o.json = serde_json::to_string_pretty(&v).unwrap_or_default();
            if o.lines.is_empty() {
                o.text = o.json.clone();
            }
        }
        Err(e) => o.error = Some(e.to_string()),
    }
    o.done = true;
}

impl NetToolsUi {
    fn needs_target(&self) -> bool {
        !matches!(
            self.tool,
            NetTool::Interfaces | NetTool::Routes | NetTool::Neighbors
        )
    }

    fn run(&mut self, rt: &tokio::runtime::Handle, ctx: &egui::Context) {
        if let Some(h) = self.running.take() {
            h.abort();
        }
        let out = Arc::new(Mutex::new(Output::default()));
        self.out = out.clone();
        let target = self.target.trim().to_string();
        let (tool, port, ipv6, count) = (self.tool, self.port, self.ipv6, self.count);
        let qtype = QTYPES[self.qtype.min(QTYPES.len() - 1)].1;
        let server = self.server.trim().to_string();
        let ctx = ctx.clone();
        let (ltx, mut lrx) = tokio::sync::mpsc::channel::<String>(256);
        let o2 = out.clone();
        let c2 = ctx.clone();
        rt.spawn(async move {
            while let Some(l) = lrx.recv().await {
                o2.lock().lines.push(l);
                c2.request_repaint();
            }
        });
        self.running = Some(rt.spawn(async move {
            let server = if server.is_empty() {
                Ok(None)
            } else {
                facterm_net::dns::parse_server(&server).map(Some)
            };
            match tool {
                NetTool::Ping => finish_json(
                    &out,
                    facterm_net::sysnet::ping(&target, count, ipv6, Some(ltx)).await,
                ),
                NetTool::Traceroute => finish_json(
                    &out,
                    facterm_net::sysnet::traceroute(&target, ipv6, 30, Some(ltx)).await,
                ),
                NetTool::Dns => match server {
                    Ok(s) => finish(&out, facterm_net::dns::lookup(&target, qtype, s).await),
                    Err(e) => finish::<facterm_net::dns::DnsResponse>(&out, Err(e)),
                },
                NetTool::Reverse => match (target.parse(), server) {
                    (Ok(ip), Ok(s)) => finish(&out, facterm_net::dns::reverse(ip, s).await),
                    (_, Err(e)) => finish::<facterm_net::dns::DnsResponse>(&out, Err(e)),
                    (Err(_), _) => {
                        let mut o = out.lock();
                        o.error = Some("Enter an IPv4 or IPv6 address.".into());
                        o.done = true;
                    }
                },
                NetTool::Whois => finish(&out, facterm_net::whois::lookup(&target).await),
                NetTool::Tcp => finish(
                    &out,
                    facterm_net::tcp::probe(&target, port, Duration::from_secs(5)).await,
                ),
                NetTool::Tls => finish(
                    &out,
                    facterm_net::tls::inspect(&target, port, &Default::default()).await,
                ),
                NetTool::Http => {
                    let url = if target.contains("://") {
                        target.clone()
                    } else {
                        format!("https://{target}")
                    };
                    finish(
                        &out,
                        facterm_net::http::probe(&url, &Default::default()).await,
                    )
                }
                NetTool::Mtu => finish(&out, facterm_net::sysnet::mtu_probe(&target, ipv6).await),
                NetTool::Interfaces => finish(&out, facterm_net::sysnet::interfaces().await),
                NetTool::Routes => finish_json(&out, facterm_net::sysnet::routes().await),
                NetTool::Neighbors => finish(&out, facterm_net::sysnet::neighbors().await),
                NetTool::Subnet => finish(&out, facterm_net::ip::subnet(&target)),
            }
            ctx.request_repaint();
        }));
    }
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut NetToolsUi,
    rt: &tokio::runtime::Handle,
    t: &Tokens,
) {
    egui::Window::new("Network tools")
        .open(open)
        .collapsible(false)
        .default_size([760.0, 520.0])
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(150.0);
                    for (tool, label) in TOOLS {
                        if ui.selectable_label(st.tool == *tool, *label).clicked() {
                            st.tool = *tool;
                        }
                    }
                });
                ui.separator();
                ui.vertical(|ui| {
                    let mut go = false;
                    ui.horizontal(|ui| {
                        if st.needs_target() {
                            let hint = match st.tool {
                                NetTool::Subnet => "192.0.2.0/24 or 2001:db8::/48",
                                NetTool::Http => "https://example.com/",
                                NetTool::Reverse => "192.0.2.10",
                                _ => "host name or address",
                            };
                            let r = ui.add_sized(
                                [280.0, 26.0],
                                egui::TextEdit::singleline(&mut st.target)
                                    .hint_text(hint)
                                    .font(egui::TextStyle::Monospace),
                            );
                            go |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        }
                        if matches!(st.tool, NetTool::Tcp | NetTool::Tls) {
                            ui.label("Port");
                            ui.add(egui::DragValue::new(&mut st.port).range(1..=65535));
                        }
                        if matches!(st.tool, NetTool::Ping | NetTool::Traceroute | NetTool::Mtu) {
                            ui.checkbox(&mut st.ipv6, "IPv6");
                        }
                        if st.tool == NetTool::Ping {
                            ui.label("Count");
                            ui.add(egui::DragValue::new(&mut st.count).range(1..=100));
                        }
                    });
                    if matches!(st.tool, NetTool::Dns | NetTool::Reverse) {
                        ui.horizontal(|ui| {
                            if st.tool == NetTool::Dns {
                                egui::ComboBox::from_id_salt("qtype")
                                    .width(80.0)
                                    .selected_text(QTYPES[st.qtype].0)
                                    .show_ui(ui, |ui| {
                                        for (i, (n, _)) in QTYPES.iter().enumerate() {
                                            ui.selectable_value(&mut st.qtype, i, *n);
                                        }
                                    });
                            }
                            ui.add_sized(
                                [200.0, 24.0],
                                egui::TextEdit::singleline(&mut st.server)
                                    .hint_text("DNS server (empty: system)"),
                            );
                        });
                    }
                    ui.horizontal(|ui| {
                        let busy = st.running.as_ref().is_some_and(|h| !h.is_finished());
                        let ok = !st.needs_target() || !st.target.trim().is_empty();
                        if busy {
                            ui.spinner();
                            if kit::secondary_button_icon(ui, icons::STOP, "Stop", t).clicked()
                                && let Some(h) = st.running.take()
                            {
                                h.abort();
                                st.out.lock().done = true;
                            }
                        } else if ui
                            .add_enabled_ui(ok, |ui| {
                                kit::primary_button_icon(ui, icons::PLAY, "Run", t)
                            })
                            .inner
                            .clicked()
                            || (go && ok)
                        {
                            st.run(rt, ctx);
                        }
                        let o = st.out.lock();
                        let text = if o.text.is_empty() {
                            o.lines.join("\n")
                        } else {
                            o.text.clone()
                        };
                        if !text.is_empty() {
                            if kit::secondary_button_icon(ui, icons::COPY, "Copy", t).clicked() {
                                ui.ctx().copy_text(text.clone());
                            }
                            if kit::secondary_button_icon(ui, icons::FLOPPY, "Export…", t).clicked()
                                && let Some(p) = rfd::FileDialog::new()
                                    .add_filter("Text", &["txt"])
                                    .add_filter("JSON", &["json"])
                                    .set_file_name("facterm-network.txt")
                                    .save_file()
                            {
                                let json = p.extension().is_some_and(|e| e == "json");
                                let body = if json && !o.json.is_empty() {
                                    o.json.clone()
                                } else {
                                    text.clone()
                                };
                                let _ = std::fs::write(p, body);
                            }
                        }
                    });
                    ui.separator();
                    let o = st.out.lock();
                    if let Some(e) = &o.error {
                        ui.colored_label(t.danger, e);
                    }
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            let mut body = if o.text.is_empty() {
                                o.lines.join("\n")
                            } else {
                                o.text.clone()
                            };
                            ui.add(
                                egui::TextEdit::multiline(&mut body)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(f32::INFINITY)
                                    .interactive(true),
                            );
                        });
                });
            });
        });
}
