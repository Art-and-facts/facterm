//! Network toolkit window: one target, one tool at a time, output streamed
//! as it arrives, export as text or JSON. Backends live in `facterm-net`;
//! nothing here scans networks.

use crate::theme::Tokens;
use crate::ui::{icons, kit, tool_parts as parts};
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

const TOOLS: &[(NetTool, &str, &str)] = &[
    (
        NetTool::Ping,
        "Ping",
        "Checks that a host answers, and how fast.",
    ),
    (
        NetTool::Traceroute,
        "Traceroute",
        "Lists the routers on the way to a host.",
    ),
    (
        NetTool::Dns,
        "DNS lookup",
        "Asks a DNS server for the records of a name.",
    ),
    (
        NetTool::Reverse,
        "Reverse DNS",
        "Finds the name that belongs to an address.",
    ),
    (
        NetTool::Whois,
        "Whois",
        "Shows who registered a domain or an address.",
    ),
    (
        NetTool::Tcp,
        "TCP port test",
        "Checks that a TCP port accepts connections.",
    ),
    (
        NetTool::Tls,
        "TLS / certificate",
        "Shows the certificate and protocol a server offers.",
    ),
    (
        NetTool::Http,
        "HTTP analysis",
        "Shows how a web server answers, with redirects and headers.",
    ),
    (
        NetTool::Mtu,
        "Path MTU",
        "Finds the largest packet that reaches a host whole.",
    ),
    (
        NetTool::Interfaces,
        "Interfaces",
        "Network interfaces of this computer.",
    ),
    (NetTool::Routes, "Routing table", "Routes of this computer."),
    (
        NetTool::Neighbors,
        "ARP / NDP",
        "Devices this computer has seen on its local networks.",
    ),
    (
        NetTool::Subnet,
        "Subnet calculator",
        "Range, mask and size of a network.",
    ),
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
    /// What the output on screen belongs to.
    ran: String,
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
            ran: String::new(),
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
    /// Name and description of the chosen tool.
    fn info(&self) -> (&'static str, &'static str) {
        TOOLS
            .iter()
            .find(|(k, ..)| *k == self.tool)
            .map_or(("", ""), |(_, name, about)| (name, about))
    }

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
        let name = self.info().0;
        self.ran = if self.needs_target() {
            format!("{name} · {target}")
        } else {
            name.to_string()
        };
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

/// The target and options of the chosen tool. True when Enter was pressed.
fn options(ui: &mut egui::Ui, st: &mut NetToolsUi, t: &Tokens) -> bool {
    let mut go = false;
    if st.needs_target() {
        let hint = match st.tool {
            NetTool::Subnet => "192.0.2.0/24 or 2001:db8::/48",
            NetTool::Http => "https://example.com/",
            NetTool::Reverse => "192.0.2.10",
            _ => "Host name or address",
        };
        let label = match st.tool {
            NetTool::Subnet => "Network",
            NetTool::Http => "Address",
            NetTool::Reverse => "IP address",
            NetTool::Dns | NetTool::Whois => "Name",
            _ => "Host",
        };
        parts::form_row(ui, label, |ui| {
            let width = ui.available_width();
            let edit = egui::TextEdit::singleline(&mut st.target)
                .hint_text(hint)
                .font(egui::FontId::monospace(kit::BODY));
            let r = parts::named(parts::field(ui, edit, width, t), label);
            go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        });
    }
    if matches!(st.tool, NetTool::Tcp | NetTool::Tls) {
        parts::form_row(ui, "Port", |ui| {
            let r = ui.add(egui::DragValue::new(&mut st.port).range(1..=65535));
            parts::named(r, "Port");
        });
    }
    if st.tool == NetTool::Ping {
        parts::form_row(ui, "Count", |ui| {
            let r = ui.add(egui::DragValue::new(&mut st.count).range(1..=100));
            parts::named(r, "Count");
        });
    }
    if matches!(st.tool, NetTool::Ping | NetTool::Traceroute | NetTool::Mtu) {
        parts::form_row(ui, "Protocol", |ui| {
            kit::segmented(
                ui,
                &mut st.ipv6,
                &[(false, None, "IPv4"), (true, None, "IPv6")],
                t,
            );
        });
    }
    if st.tool == NetTool::Dns {
        parts::form_row(ui, "Record", |ui| {
            let r = egui::ComboBox::from_id_salt("qtype")
                .width(96.0)
                .selected_text(QTYPES[st.qtype].0)
                .show_ui(ui, |ui| {
                    for (i, (n, _)) in QTYPES.iter().enumerate() {
                        ui.selectable_value(&mut st.qtype, i, *n);
                    }
                });
            parts::named(r.response, "Record");
        });
    }
    if matches!(st.tool, NetTool::Dns | NetTool::Reverse) {
        parts::form_row(ui, "DNS server", |ui| {
            let width = ui.available_width();
            let edit = egui::TextEdit::singleline(&mut st.server).hint_text("Empty: the system's");
            parts::named(parts::field(ui, edit, width, t), "DNS server");
        });
    }
    go
}

/// Copy and export of what the last run printed.
fn output_actions(ui: &mut egui::Ui, o: &Output, text: &str, t: &Tokens) {
    if kit::icon_button(ui, icons::FLOPPY, "Export…", false, t).clicked()
        && let Some(p) = rfd::FileDialog::new()
            .add_filter("Text", &["txt"])
            .add_filter("JSON", &["json"])
            .set_file_name("facterm-network.txt")
            .save_file()
    {
        let json = p.extension().is_some_and(|e| e == "json") && !o.json.is_empty();
        let _ = std::fs::write(p, if json { &o.json } else { text });
    }
    if kit::icon_button(ui, icons::COPY, "Copy", false, t).clicked() {
        ui.ctx().copy_text(text.to_string());
    }
}

fn output(ui: &mut egui::Ui, st: &NetToolsUi, t: &Tokens) {
    let o = st.out.lock();
    let joined;
    let mut text: &str = if o.text.is_empty() {
        joined = o.lines.join("\n");
        &joined
    } else {
        &o.text
    };
    if let Some(e) = &o.error {
        parts::error(ui, e, t);
    }
    if text.is_empty() {
        if o.error.is_none() && !st.ran.is_empty() {
            parts::help(
                ui,
                if o.done {
                    "Nothing to show."
                } else {
                    "Waiting for an answer…"
                },
                t,
            );
        }
        return;
    }
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            output_actions(ui, &o, text, t);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(parts::meta(&st.ran, t)).truncate());
            });
        });
    });
    parts::code_frame(ui, t, |ui| {
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let r = ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .font(egui::FontId::monospace(kit::META))
                        .frame(egui::Frame::NONE)
                        .desired_width(f32::INFINITY),
                );
                parts::named(r, "Result");
            });
    });
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut NetToolsUi,
    rt: &tokio::runtime::Handle,
    t: &Tokens,
) {
    parts::window(ctx, "Network tools", open, [760.0, 520.0])
        .min_width(560.0)
        .show(ctx, |ui| {
            let [mut list, mut main] = parts::split(ui, 160.0, t);
            egui::ScrollArea::vertical()
                .id_salt("net-tools")
                .auto_shrink([false, false])
                .show(&mut list, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (tool, label, _) in TOOLS {
                        let on = st.tool == *tool;
                        let r = parts::row(ui, label, on, 28.0, t, |ui| {
                            ui.label(*label);
                        });
                        if r.clicked() {
                            st.tool = *tool;
                        }
                    }
                });
            let ui = &mut main;
            let (name, about) = st.info();
            ui.label(egui::RichText::new(name).font(kit::semibold(15.0)));
            parts::help(ui, about, t);
            ui.add_space(4.0);
            let go = options(ui, st, t);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let busy = st.running.as_ref().is_some_and(|h| !h.is_finished());
                let ok = !st.needs_target() || !st.target.trim().is_empty();
                if busy {
                    if kit::secondary_button_icon(ui, icons::STOP, "Stop", t).clicked()
                        && let Some(h) = st.running.take()
                    {
                        h.abort();
                        st.out.lock().done = true;
                    }
                    ui.spinner();
                } else if ui
                    .add_enabled_ui(ok, |ui| kit::primary_button_icon(ui, icons::PLAY, "Run", t))
                    .inner
                    .on_disabled_hover_text("Enter what to test first")
                    .clicked()
                    || (go && ok)
                {
                    st.run(rt, ctx);
                }
            });
            ui.add_space(4.0);
            output(ui, st, t);
        });
}
