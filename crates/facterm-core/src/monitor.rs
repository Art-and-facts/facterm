//! Agentless server monitoring over SSH: the probe commands, a parser for
//! their output, rates between two samples, a bounded history, thresholds
//! with alert hysteresis and a comparison table. Pure logic; the SSH engine
//! runs [`DETECT`] once, then [`probe_for`] every interval.
//!
//! Each probe is a single `sh -c '…'` so it behaves the same whatever the
//! login shell (bash, zsh, fish, csh). Probes are read-only: they only read
//! `/proc`, `sysctl`, `df`, `ps`, `netstat` and never write, install or sudo.
//! Output is split into sections by lines `@@facterm:<name>`.

use crate::logging::civil;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

/// Command to detect the remote OS (`uname -s`).
pub const DETECT: &str = "uname -s";

/// Section marker prefix in probe output.
pub const MARKER: &str = "@@facterm:";

/// Linux probe (procps or busybox userland).
pub const LINUX_PROBE: &str = "sh -c 'LC_ALL=C; export LC_ALL; \
echo @@facterm:uname; uname -snrm 2>/dev/null; \
echo @@facterm:stat; grep \"^cpu\" /proc/stat 2>/dev/null; \
echo @@facterm:meminfo; cat /proc/meminfo 2>/dev/null; \
echo @@facterm:loadavg; cat /proc/loadavg 2>/dev/null; \
echo @@facterm:uptime; cat /proc/uptime 2>/dev/null; \
echo @@facterm:nproc; nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null; \
echo @@facterm:df; df -P -k 2>/dev/null; \
echo @@facterm:netdev; cat /proc/net/dev 2>/dev/null; \
echo @@facterm:ps; \
if ps -eo pid,user,pcpu,pmem,rss,comm --sort=-pcpu >/dev/null 2>&1; \
then ps -eo pid,user,pcpu,pmem,rss,comm --sort=-pcpu | head -n 16; \
else ps -o pid,user,rss,comm 2>/dev/null || ps; fi; \
echo @@facterm:end'";

/// macOS probe (best effort: no CPU tick counters, CPU % is the sum of
/// per-process `%cpu` divided by the CPU count).
pub const DARWIN_PROBE: &str = "sh -c 'LC_ALL=C; export LC_ALL; \
echo @@facterm:uname; uname -snrm 2>/dev/null; \
echo @@facterm:now; date +%s; \
echo @@facterm:sysctl; sysctl hw.ncpu hw.memsize vm.loadavg kern.boottime vm.swapusage 2>/dev/null; \
echo @@facterm:vmstat; vm_stat 2>/dev/null; \
echo @@facterm:df; df -P -k 2>/dev/null; \
echo @@facterm:netstat; netstat -ibn 2>/dev/null; \
echo @@facterm:pscpu; ps -A -o %cpu= 2>/dev/null; \
echo @@facterm:ps; ps -Ao pid,user,pcpu,pmem,rss,comm -r 2>/dev/null | head -n 16; \
echo @@facterm:end'";

/// FreeBSD probe (`kern.cp_time` gives tick counters like `/proc/stat`).
pub const FREEBSD_PROBE: &str = "sh -c 'LC_ALL=C; export LC_ALL; \
echo @@facterm:uname; uname -snrm 2>/dev/null; \
echo @@facterm:now; date +%s; \
echo @@facterm:sysctl; sysctl hw.ncpu hw.physmem vm.loadavg kern.boottime kern.cp_time kern.cp_times \
vm.stats.vm.v_page_size vm.stats.vm.v_free_count vm.stats.vm.v_inactive_count vm.stats.vm.v_cache_count 2>/dev/null; \
echo @@facterm:swapinfo; swapinfo -k 2>/dev/null; \
echo @@facterm:df; df -P -k 2>/dev/null; \
echo @@facterm:netstat; netstat -ibn 2>/dev/null; \
echo @@facterm:ps; ps -Ao pid,user,pcpu,pmem,rss,comm -r 2>/dev/null | head -n 16; \
echo @@facterm:end'";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    #[default]
    Linux,
    Darwin,
    FreeBsd,
}

impl Os {
    /// From `uname -s` output; unknown systems are treated as Linux-like.
    pub fn detect(uname_s: &str) -> Os {
        let s = uname_s.trim().to_ascii_lowercase();
        if s.starts_with("darwin") {
            Os::Darwin
        } else if s.contains("bsd") || s.starts_with("dragonfly") {
            Os::FreeBsd
        } else {
            Os::Linux
        }
    }
}

/// The probe for a `uname -s` result.
pub fn probe_for(uname_s: &str) -> &'static str {
    match Os::detect(uname_s) {
        Os::Linux => LINUX_PROBE,
        Os::Darwin => DARWIN_PROBE,
        Os::FreeBsd => FREEBSD_PROBE,
    }
}

/// Cumulative CPU time counters (jiffies or ticks). `idle` includes iowait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    pub mount: String,
    pub fs: String,
    /// Bytes.
    pub total: u64,
    pub used: u64,
    pub avail: u64,
    /// Used percent as `df` computes it (used / (used + avail)).
    pub pct: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetIf {
    pub name: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_errs: u64,
    pub tx_errs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proc {
    pub pid: u32,
    pub user: String,
    pub cpu_pct: Option<f64>,
    pub mem_pct: Option<f64>,
    pub rss_kb: Option<u64>,
    pub command: String,
}

/// One parsed probe run. Memory values are bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub at: SystemTime,
    pub os: Os,
    pub hostname: String,
    /// `<sysname> <release> <machine>`.
    pub kernel: String,
    pub uptime_secs: Option<f64>,
    pub load: Option<[f64; 3]>,
    pub cpu_count: u32,
    pub cpu_total: Option<CpuTimes>,
    pub cpu_per: Vec<CpuTimes>,
    /// Instant CPU % when no counters exist (macOS).
    pub cpu_pct_instant: Option<f64>,
    pub mem_total: u64,
    pub mem_available: u64,
    pub mem_used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub disks: Vec<Disk>,
    pub net: Vec<NetIf>,
    pub processes: Vec<Proc>,
    pub warnings: Vec<String>,
}

impl Sample {
    fn empty(os: Os, at: SystemTime) -> Sample {
        Sample {
            at,
            os,
            hostname: String::new(),
            kernel: String::new(),
            uptime_secs: None,
            load: None,
            cpu_count: 0,
            cpu_total: None,
            cpu_per: Vec::new(),
            cpu_pct_instant: None,
            mem_total: 0,
            mem_available: 0,
            mem_used: 0,
            swap_total: 0,
            swap_used: 0,
            disks: Vec::new(),
            net: Vec::new(),
            processes: Vec::new(),
            warnings: Vec::new(),
        }
    }

    pub fn mem_pct(&self) -> Option<f64> {
        pct(self.mem_used, self.mem_total)
    }

    /// `None` when the host has no swap.
    pub fn swap_pct(&self) -> Option<f64> {
        pct(self.swap_used, self.swap_total)
    }

    pub fn max_disk_pct(&self) -> Option<f64> {
        self.disks.iter().map(|d| d.pct).reduce(f64::max)
    }
}

fn pct(used: u64, total: u64) -> Option<f64> {
    (total > 0).then(|| (used as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

/// Split probe output into `(section, lines)`. Text before the first
/// marker (login banners, rc-file noise) is ignored.
fn sections(output: &str) -> HashMap<String, Vec<&str>> {
    let mut map: HashMap<String, Vec<&str>> = HashMap::new();
    let mut cur: Option<String> = None;
    for line in output.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(name) = line.trim().strip_prefix(MARKER) {
            let name = name.trim().to_string();
            map.entry(name.clone()).or_default();
            cur = Some(name);
        } else if let Some(c) = &cur {
            map.entry(c.clone()).or_default().push(line);
        }
    }
    map
}

/// Parse the output of the probe for `os`.
pub fn parse_sample(os: Os, output: &str, at: SystemTime) -> Result<Sample, String> {
    let sec = sections(output);
    if sec.is_empty() {
        return Err("no probe sections in output (is the probe running in sh?)".into());
    }
    let mut s = Sample::empty(os, at);
    let get = |name: &str| sec.get(name).map(Vec::as_slice).unwrap_or(&[]);
    if !sec.contains_key("end") {
        s.warnings.push("probe output was cut short".into());
    }
    parse_uname(get("uname"), &mut s);
    match os {
        Os::Linux => parse_linux(&sec, &mut s),
        Os::Darwin | Os::FreeBsd => parse_bsd(os, &sec, &mut s),
    }
    s.disks = parse_df(get("df"), &mut s.warnings);
    s.processes = parse_ps(get("ps"));
    if s.cpu_count == 0 {
        s.cpu_count = (s.cpu_per.len() as u32).max(1);
    }
    s.mem_used = s.mem_total.saturating_sub(s.mem_available);
    if s.hostname.is_empty() && s.mem_total == 0 && s.cpu_total.is_none() && s.disks.is_empty() {
        return Err("probe output contained no usable data".into());
    }
    Ok(s)
}

fn parse_uname(lines: &[&str], s: &mut Sample) {
    let Some(line) = lines.iter().find(|l| !l.trim().is_empty()) else {
        s.warnings.push("uname missing".into());
        return;
    };
    let f: Vec<&str> = line.split_whitespace().collect();
    match f.as_slice() {
        [sys, host, rel, mach, ..] => {
            s.hostname = host.to_string();
            s.kernel = format!("{sys} {rel} {mach}");
        }
        [sys, host, rest @ ..] => {
            s.hostname = host.to_string();
            s.kernel = std::iter::once(*sys)
                .chain(rest.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
        }
        _ => s.kernel = line.trim().to_string(),
    }
}

fn nums(s: &str) -> Vec<u64> {
    s.split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect()
}

fn parse_linux(sec: &HashMap<String, Vec<&str>>, s: &mut Sample) {
    let get = |name: &str| sec.get(name).map(Vec::as_slice).unwrap_or(&[]);
    // /proc/stat: user nice system idle iowait irq softirq steal guest guest_nice.
    // guest time is already counted in user, so only the first 8 are summed.
    for line in get("stat") {
        let mut it = line.split_whitespace();
        let Some(label) = it.next() else { continue };
        if !label.starts_with("cpu") {
            continue;
        }
        let v: Vec<u64> = it.filter_map(|t| t.parse().ok()).collect();
        if v.len() < 4 {
            continue;
        }
        let total = v.iter().take(8).fold(0u64, |a, b| a.saturating_add(*b));
        let idle = v[3].saturating_add(v.get(4).copied().unwrap_or(0));
        let t = CpuTimes { total, idle };
        if label == "cpu" {
            s.cpu_total = Some(t);
        } else {
            s.cpu_per.push(t);
        }
    }
    if s.cpu_total.is_none() {
        s.warnings.push("/proc/stat missing".into());
    }

    let mut mi: HashMap<&str, u64> = HashMap::new();
    for line in get("meminfo") {
        if let Some((k, v)) = line.split_once(':') {
            let kb = nums(v).first().copied().unwrap_or(0);
            mi.insert(k.trim(), kb.saturating_mul(1024));
        }
    }
    if mi.is_empty() {
        s.warnings.push("/proc/meminfo missing".into());
    }
    s.mem_total = mi.get("MemTotal").copied().unwrap_or(0);
    s.mem_available = match mi.get("MemAvailable") {
        Some(v) => *v,
        // Kernels before 3.14 lack MemAvailable.
        None => ["MemFree", "Buffers", "Cached"]
            .iter()
            .map(|k| mi.get(k).copied().unwrap_or(0))
            .fold(0u64, u64::saturating_add),
    }
    .min(s.mem_total);
    s.swap_total = mi.get("SwapTotal").copied().unwrap_or(0);
    s.swap_used = s
        .swap_total
        .saturating_sub(mi.get("SwapFree").copied().unwrap_or(0));

    if let Some(line) = get("loadavg").first() {
        let f: Vec<f64> = line
            .split_whitespace()
            .take(3)
            .filter_map(|t| t.parse().ok())
            .collect();
        if let [a, b, c] = f[..] {
            s.load = Some([a, b, c]);
        }
    }
    s.uptime_secs = get("uptime")
        .first()
        .and_then(|l| l.split_whitespace().next())
        .and_then(|t| t.parse::<f64>().ok())
        .filter(|u| u.is_finite() && *u >= 0.0);
    s.cpu_count = get("nproc")
        .iter()
        .find_map(|l| l.trim().parse::<u32>().ok())
        .unwrap_or(0);

    for line in get("netdev") {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || name.contains('|') || name == "lo" {
            continue;
        }
        let v = nums(rest);
        if v.len() < 11 {
            continue;
        }
        s.net.push(NetIf {
            name: name.to_string(),
            rx_bytes: v[0],
            rx_errs: v[2],
            tx_bytes: v[8],
            tx_errs: v[10],
        });
    }
}

/// `"2048.00M"` → bytes.
fn size_with_suffix(t: &str) -> Option<u64> {
    let t = t.trim().trim_end_matches(',');
    let (num, mult) = match t.chars().last()? {
        'K' | 'k' => (&t[..t.len() - 1], 1024.0),
        'M' | 'm' => (&t[..t.len() - 1], 1024.0 * 1024.0),
        'G' | 'g' => (&t[..t.len() - 1], 1024.0 * 1024.0 * 1024.0),
        'T' | 't' => (&t[..t.len() - 1], 1024.0f64.powi(4)),
        _ => (t, 1.0),
    };
    let v: f64 = num.parse().ok()?;
    (v.is_finite() && v >= 0.0).then_some((v * mult) as u64)
}

fn parse_bsd(os: Os, sec: &HashMap<String, Vec<&str>>, s: &mut Sample) {
    let get = |name: &str| sec.get(name).map(Vec::as_slice).unwrap_or(&[]);
    let mut sc: HashMap<&str, &str> = HashMap::new();
    for line in get("sysctl") {
        if let Some((k, v)) = line.split_once(':') {
            sc.insert(k.trim(), v.trim());
        }
    }
    if sc.is_empty() {
        s.warnings.push("sysctl output missing".into());
    }
    let num = |k: &str| sc.get(k).and_then(|v| v.parse::<u64>().ok());
    s.cpu_count = num("hw.ncpu").unwrap_or(0) as u32;
    s.mem_total = num("hw.memsize").or_else(|| num("hw.physmem")).unwrap_or(0);
    if let Some(v) = sc.get("vm.loadavg") {
        let f: Vec<f64> = v
            .trim_matches(|c| c == '{' || c == '}' || c == ' ')
            .split_whitespace()
            .filter_map(|t| t.parse().ok())
            .collect();
        if f.len() >= 3 {
            s.load = Some([f[0], f[1], f[2]]);
        }
    }
    let now = get("now").iter().find_map(|l| l.trim().parse::<u64>().ok());
    // kern.boottime: { sec = 1700000000, usec = 0 } Tue Nov 14 ...
    let boot = sc.get("kern.boottime").and_then(|v| {
        let i = v.find("sec =")?;
        v[i + 5..]
            .trim_start()
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse::<u64>()
            .ok()
    });
    if let (Some(now), Some(boot)) = (now, boot) {
        s.uptime_secs = Some(now.saturating_sub(boot) as f64);
    }

    if os == Os::FreeBsd {
        // user nice sys intr idle
        let ticks = |v: &[u64]| -> Option<CpuTimes> {
            (v.len() >= 5).then(|| CpuTimes {
                total: v.iter().take(5).fold(0u64, |a, b| a.saturating_add(*b)),
                idle: v[4],
            })
        };
        s.cpu_total = sc.get("kern.cp_time").and_then(|v| ticks(&nums(v)));
        if let Some(v) = sc.get("kern.cp_times") {
            let all = nums(v);
            s.cpu_per = all
                .as_chunks::<5>()
                .0
                .iter()
                .filter_map(|c| ticks(c))
                .collect();
        }
        let page = num("vm.stats.vm.v_page_size").unwrap_or(4096);
        let free_pages = ["v_free_count", "v_inactive_count", "v_cache_count"]
            .iter()
            .filter_map(|k| num(&format!("vm.stats.vm.{k}")))
            .fold(0u64, u64::saturating_add);
        s.mem_available = free_pages.saturating_mul(page).min(s.mem_total);
        // swapinfo -k: Device 1K-blocks Used Avail Capacity
        for line in get("swapinfo").iter().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.first() == Some(&"Total") {
                continue;
            }
            if let (Some(t), Some(u)) = (
                f.get(1).and_then(|x| x.parse::<u64>().ok()),
                f.get(2).and_then(|x| x.parse::<u64>().ok()),
            ) {
                s.swap_total = s.swap_total.saturating_add(t.saturating_mul(1024));
                s.swap_used = s.swap_used.saturating_add(u.saturating_mul(1024));
            }
        }
    } else {
        // vm_stat: "(page size of 16384 bytes)", "Pages active: 123."
        let vm = get("vmstat");
        let page = vm
            .first()
            .and_then(|l| {
                let i = l.find("page size of")?;
                l[i + 12..].split_whitespace().next()?.parse::<u64>().ok()
            })
            .unwrap_or(4096);
        let mut pages: HashMap<String, u64> = HashMap::new();
        for line in vm.iter().skip(1) {
            if let Some((k, v)) = line.split_once(':')
                && let Ok(n) = v.trim().trim_end_matches('.').parse::<u64>()
            {
                pages.insert(k.trim().trim_matches('"').to_string(), n);
            }
        }
        if pages.is_empty() {
            s.warnings.push("vm_stat missing".into());
        }
        let p = |k: &str| pages.get(k).copied().unwrap_or(0);
        // Used the way Activity Monitor counts it: app + wired + compressed.
        let used_pages = p("Pages active")
            .saturating_add(p("Pages wired down"))
            .saturating_add(p("Pages occupied by compressor"));
        let used = used_pages.saturating_mul(page).min(s.mem_total);
        s.mem_available = s.mem_total - used;
        // vm.swapusage: total = 2048.00M  used = 1024.50M  free = 1023.50M
        if let Some(v) = sc.get("vm.swapusage") {
            let t: Vec<&str> = v.split_whitespace().collect();
            for w in t.windows(3) {
                if w[1] == "=" {
                    match w[0] {
                        "total" => s.swap_total = size_with_suffix(w[2]).unwrap_or(0),
                        "used" => s.swap_used = size_with_suffix(w[2]).unwrap_or(0),
                        _ => {}
                    }
                }
            }
        }
        let cpu_sum: f64 = get("pscpu")
            .iter()
            .filter_map(|l| l.trim().replace(',', ".").parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .sum();
        if !get("pscpu").is_empty() {
            let n = s.cpu_count.max(1) as f64;
            s.cpu_pct_instant = Some((cpu_sum / n).clamp(0.0, 100.0));
        }
    }
    s.net = parse_netstat_ibn(get("netstat"));
}

/// `netstat -ibn` (macOS / FreeBSD). Uses link-level rows (`<Link#n>`);
/// numeric columns are matched to the header from the right because the
/// Address column is sometimes empty.
fn parse_netstat_ibn(lines: &[&str]) -> Vec<NetIf> {
    let Some(header) = lines.first() else {
        return Vec::new();
    };
    let h: Vec<&str> = header.split_whitespace().collect();
    let Some(addr) = h.iter().position(|c| *c == "Address") else {
        return Vec::new();
    };
    let tail = &h[addr + 1..];
    let col = |name: &str| tail.iter().position(|c| *c == name);
    let (Some(ib), Some(ob)) = (col("Ibytes"), col("Obytes")) else {
        return Vec::new();
    };
    let (ie, oe) = (col("Ierrs"), col("Oerrs"));
    let mut out: Vec<NetIf> = Vec::new();
    for line in &lines[1..] {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < tail.len() + 3 || !f.get(2).is_some_and(|n| n.starts_with("<Link")) {
            continue;
        }
        let name = f[0].trim_end_matches('*');
        if name.starts_with("lo") || out.iter().any(|n| n.name == name) {
            continue;
        }
        let vals = &f[f.len() - tail.len()..];
        let n = |i: Option<usize>| {
            i.and_then(|i| vals.get(i))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        };
        out.push(NetIf {
            name: name.to_string(),
            rx_bytes: n(Some(ib)),
            tx_bytes: n(Some(ob)),
            rx_errs: n(ie),
            tx_errs: n(oe),
        });
    }
    out
}

const PSEUDO_FS: &[&str] = &[
    "tmpfs",
    "devtmpfs",
    "overlay",
    "squashfs",
    "udev",
    "shm",
    "none",
    "proc",
    "sysfs",
    "cgroup",
    "cgroup2",
    "devfs",
    "fdescfs",
    "procfs",
    "linprocfs",
    "run",
    "efivarfs",
];

fn skip_mount(fs: &str, mount: &str) -> bool {
    PSEUDO_FS.contains(&fs)
        || fs.starts_with("map ")
        || fs.starts_with("/dev/loop")
        || mount.starts_with("/snap/")
        || mount.starts_with("/proc")
        || mount.starts_with("/sys")
        || mount == "/dev"
        || mount.starts_with("/dev/")
        || mount.starts_with("/run")
        || (mount.starts_with("/System/Volumes/") && mount != "/System/Volumes/Data")
        || mount.starts_with("/private/var/vm")
}

/// `df -P -k`: Filesystem 1024-blocks Used Available Capacity Mounted-on.
fn parse_df(lines: &[&str], warnings: &mut Vec<String>) -> Vec<Disk> {
    if lines.is_empty() {
        warnings.push("df output missing".into());
    }
    let mut out = Vec::new();
    for line in lines {
        // The mount point (last column) may contain spaces; find the
        // capacity column ("NN%") and split around it.
        let f: Vec<&str> = line.split_whitespace().collect();
        let Some(ci) = f.iter().position(|t| {
            t.ends_with('%') && t.len() > 1 && t[..t.len() - 1].chars().all(|c| c.is_ascii_digit())
        }) else {
            continue;
        };
        if ci < 4 {
            continue;
        }
        let parse = |t: &str| t.parse::<u64>().ok();
        let (Some(total), Some(used), Some(avail)) =
            (parse(f[ci - 3]), parse(f[ci - 2]), parse(f[ci - 1]))
        else {
            continue;
        };
        let fs = f[..ci - 3].join(" ");
        let Some(mpos) = line.find(f[ci]).map(|i| i + f[ci].len()) else {
            continue;
        };
        let mount = line[mpos..].trim().to_string();
        if total == 0 || mount.is_empty() || skip_mount(&fs, &mount) {
            continue;
        }
        if out.iter().any(|d: &Disk| d.mount == mount) {
            continue;
        }
        let denom = used.saturating_add(avail);
        let pct = if denom == 0 {
            0.0
        } else {
            used as f64 / denom as f64 * 100.0
        };
        out.push(Disk {
            mount,
            fs,
            total: total.saturating_mul(1024),
            used: used.saturating_mul(1024),
            avail: avail.saturating_mul(1024),
            pct,
        });
    }
    out
}

/// Header-driven `ps` parser: procps, BSD/macOS and busybox (`PID USER
/// TIME COMMAND`) layouts. The last column takes the rest of the line.
/// Without a `%CPU` column processes are ordered by RSS. At most 15 kept.
fn parse_ps(lines: &[&str]) -> Vec<Proc> {
    let Some(hi) = lines.iter().position(|l| {
        l.split_whitespace()
            .next()
            .is_some_and(|t| t.eq_ignore_ascii_case("PID"))
    }) else {
        return Vec::new();
    };
    let header: Vec<String> = lines[hi]
        .split_whitespace()
        .map(|t| t.to_ascii_uppercase())
        .collect();
    let col = |names: &[&str]| header.iter().position(|h| names.contains(&h.as_str()));
    let pid_c = col(&["PID"]);
    let user_c = col(&["USER", "UID"]);
    let cpu_c = col(&["%CPU", "CPU"]);
    let mem_c = col(&["%MEM", "MEM"]);
    let rss_c = col(&["RSS", "RSZ"]);
    let n = header.len();
    let mut out: Vec<Proc> = Vec::new();
    for line in &lines[hi + 1..] {
        let mut f: Vec<&str> = Vec::with_capacity(n);
        let mut rest = line.trim_start();
        while f.len() + 1 < n && !rest.is_empty() {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            f.push(&rest[..end]);
            rest = rest[end..].trim_start();
        }
        if !rest.is_empty() {
            f.push(rest.trim_end());
        }
        if f.len() < n {
            continue;
        }
        let Some(pid) = pid_c.and_then(|i| f[i].parse::<u32>().ok()) else {
            continue;
        };
        let float = |i: Option<usize>| {
            i.and_then(|i| f[i].replace(',', ".").parse::<f64>().ok())
                .filter(|v| v.is_finite())
        };
        out.push(Proc {
            pid,
            user: user_c.map(|i| f[i].to_string()).unwrap_or_default(),
            cpu_pct: float(cpu_c),
            mem_pct: float(mem_c),
            // busybox prints large RSS as "12m".
            rss_kb: rss_c.and_then(|i| {
                let raw = f[i];
                if raw.chars().all(|c| c.is_ascii_digit()) {
                    raw.parse().ok()
                } else {
                    size_with_suffix(raw).map(|b| b / 1024)
                }
            }),
            command: f[n - 1].to_string(),
        });
    }
    if cpu_c.is_some() {
        out.sort_by(|a, b| {
            b.cpu_pct
                .unwrap_or(0.0)
                .total_cmp(&a.cpu_pct.unwrap_or(0.0))
        });
    } else {
        out.sort_by_key(|p| std::cmp::Reverse(p.rss_kb.unwrap_or(0)));
    }
    out.truncate(15);
    out
}

/// Per-interface throughput between two samples.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetRate {
    pub name: String,
    pub rx_bps: f64,
    pub tx_bps: f64,
    /// Counters went backwards (reboot, driver reload): rates are 0.
    pub reset: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskUse {
    pub mount: String,
    pub pct: f64,
}

/// Values derived from a pair of samples (or a single one: no rates).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub at: SystemTime,
    pub elapsed_secs: f64,
    pub cpu_count: u32,
    pub cpu_pct: Option<f64>,
    pub cpu_per: Vec<f64>,
    pub mem_pct: Option<f64>,
    pub swap_pct: Option<f64>,
    pub load: Option<[f64; 3]>,
    pub net: Vec<NetRate>,
    pub disks: Vec<DiskUse>,
    /// Uptime decreased between the samples: rates were not computed.
    pub rebooted: bool,
}

fn cpu_busy(prev: CpuTimes, cur: CpuTimes) -> Option<f64> {
    let dt = cur.total.checked_sub(prev.total)?;
    let di = cur.idle.checked_sub(prev.idle)?;
    if dt == 0 {
        return None;
    }
    Some(((dt.saturating_sub(di)) as f64 / dt as f64 * 100.0).clamp(0.0, 100.0))
}

/// Counter delta; a 32-bit wrap is accepted, any other decrease is a reset.
fn counter_delta(prev: u64, cur: u64) -> Option<u64> {
    if cur >= prev {
        return Some(cur - prev);
    }
    const WRAP: u64 = 1 << 32;
    if prev < WRAP && cur < WRAP {
        let d = cur + WRAP - prev;
        // A real wrap is a small step; a big "wrap" is a counter reset.
        if d < WRAP / 2 {
            return Some(d);
        }
    }
    None
}

impl Metrics {
    /// Metrics of a single sample: no CPU (unless instant) and no rates.
    pub fn single(cur: &Sample) -> Metrics {
        Metrics {
            at: cur.at,
            elapsed_secs: 0.0,
            cpu_count: cur.cpu_count,
            cpu_pct: cur.cpu_pct_instant,
            cpu_per: Vec::new(),
            mem_pct: cur.mem_pct(),
            swap_pct: cur.swap_pct(),
            load: cur.load,
            net: Vec::new(),
            disks: cur
                .disks
                .iter()
                .map(|d| DiskUse {
                    mount: d.mount.clone(),
                    pct: d.pct,
                })
                .collect(),
            rebooted: false,
        }
    }

    pub fn from_pair(prev: &Sample, cur: &Sample) -> Metrics {
        let mut m = Metrics::single(cur);
        let elapsed = cur
            .at
            .duration_since(prev.at)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        m.elapsed_secs = elapsed;
        m.rebooted = matches!((prev.uptime_secs, cur.uptime_secs), (Some(a), Some(b)) if b < a);
        if m.rebooted {
            return m;
        }
        if let (Some(p), Some(c)) = (prev.cpu_total, cur.cpu_total) {
            m.cpu_pct = cpu_busy(p, c);
        }
        if prev.cpu_per.len() == cur.cpu_per.len() {
            m.cpu_per = prev
                .cpu_per
                .iter()
                .zip(&cur.cpu_per)
                .map(|(p, c)| cpu_busy(*p, *c).unwrap_or(0.0))
                .collect();
        }
        if elapsed > 0.0 {
            for c in &cur.net {
                let Some(p) = prev.net.iter().find(|p| p.name == c.name) else {
                    continue;
                };
                let rx = counter_delta(p.rx_bytes, c.rx_bytes);
                let tx = counter_delta(p.tx_bytes, c.tx_bytes);
                let reset = rx.is_none() || tx.is_none();
                let rate = |d: Option<u64>| {
                    if reset {
                        0.0
                    } else {
                        d.unwrap_or(0) as f64 / elapsed
                    }
                };
                m.net.push(NetRate {
                    name: c.name.clone(),
                    rx_bps: rate(rx),
                    tx_bps: rate(tx),
                    reset,
                });
            }
        }
        m
    }

    pub fn max_disk_pct(&self) -> Option<f64> {
        self.disks.iter().map(|d| d.pct).reduce(f64::max)
    }

    pub fn load_per_core(&self) -> Option<f64> {
        self.load.map(|l| l[0] / self.cpu_count.max(1) as f64)
    }

    pub fn point(&self) -> Point {
        let (rx, tx) = self
            .net
            .iter()
            .fold((0.0, 0.0), |(r, t), n| (r + n.rx_bps, t + n.tx_bps));
        let has_rates = !self.net.is_empty();
        Point {
            at: self.at,
            cpu: self.cpu_pct,
            mem_pct: self.mem_pct,
            swap_pct: self.swap_pct,
            load1: self.load.map(|l| l[0]),
            cpu_count: self.cpu_count,
            rx_bps: has_rates.then_some(rx),
            tx_bps: has_rates.then_some(tx),
            max_disk_pct: self.max_disk_pct(),
        }
    }
}

/// One history point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub at: SystemTime,
    pub cpu: Option<f64>,
    pub mem_pct: Option<f64>,
    pub swap_pct: Option<f64>,
    pub load1: Option<f64>,
    pub cpu_count: u32,
    pub rx_bps: Option<f64>,
    pub tx_bps: Option<f64>,
    pub max_disk_pct: Option<f64>,
}

impl Point {
    pub fn load_per_core(&self) -> Option<f64> {
        self.load1.map(|l| l / self.cpu_count.max(1) as f64)
    }
}

fn unix(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn iso(t: SystemTime) -> String {
    let (d, h) = civil(unix(t));
    format!("{d}T{h}Z")
}

/// Bounded ring buffer of points for one server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct History {
    capacity: usize,
    points: VecDeque<Point>,
}

impl Default for History {
    fn default() -> Self {
        History::new(History::DEFAULT_CAPACITY)
    }
}

impl History {
    /// 720 points: one hour at 5 s, or 12 hours at 1 min.
    pub const DEFAULT_CAPACITY: usize = 720;

    pub fn new(capacity: usize) -> History {
        History {
            capacity: capacity.max(1),
            points: VecDeque::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn set_capacity(&mut self, capacity: usize) {
        self.capacity = capacity.max(1);
        while self.points.len() > self.capacity {
            self.points.pop_front();
        }
    }

    pub fn push(&mut self, p: Point) {
        if self.points.len() >= self.capacity {
            self.points.pop_front();
        }
        self.points.push_back(p);
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn latest(&self) -> Option<&Point> {
        self.points.back()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Point> {
        self.points.iter()
    }

    pub fn clear(&mut self) {
        self.points.clear();
    }

    /// CSV with a header; missing values are empty cells.
    pub fn export_csv(&self) -> String {
        let mut out = String::from(
            "time,unix,cpu_pct,mem_pct,swap_pct,load1,cpu_count,rx_bps,tx_bps,max_disk_pct\n",
        );
        let f = |v: Option<f64>| v.map(|v| format!("{v:.2}")).unwrap_or_default();
        for p in &self.points {
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{}\n",
                iso(p.at),
                unix(p.at),
                f(p.cpu),
                f(p.mem_pct),
                f(p.swap_pct),
                f(p.load1),
                p.cpu_count,
                f(p.rx_bps),
                f(p.tx_bps),
                f(p.max_disk_pct),
            ));
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    pub warn: f64,
    pub crit: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thresholds {
    /// Percent.
    pub cpu: Limit,
    pub mem: Limit,
    pub swap: Limit,
    pub disk: Limit,
    /// 1-minute load divided by CPU count.
    pub load_per_core: Limit,
    /// Percentage points a value must drop below a limit to clear it.
    pub hysteresis_pct: f64,
    /// Same for load per core.
    pub hysteresis_load: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            cpu: Limit {
                warn: 85.0,
                crit: 95.0,
            },
            mem: Limit {
                warn: 85.0,
                crit: 95.0,
            },
            swap: Limit {
                warn: 50.0,
                crit: 80.0,
            },
            disk: Limit {
                warn: 85.0,
                crit: 95.0,
            },
            load_per_core: Limit {
                warn: 1.5,
                crit: 3.0,
            },
            hysteresis_pct: 5.0,
            hysteresis_load: 0.25,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Metric {
    Cpu,
    Mem,
    Swap,
    Disk,
    Load,
}

impl Metric {
    pub fn label(self) -> &'static str {
        match self {
            Metric::Cpu => "CPU",
            Metric::Mem => "Memory",
            Metric::Swap => "Swap",
            Metric::Disk => "Disk",
            Metric::Load => "Load per core",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Warn,
    Crit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    pub metric: Metric,
    /// Mount point for per-disk alerts, otherwise empty.
    pub subject: String,
    pub level: Level,
    pub value: f64,
    pub threshold: f64,
    pub message: String,
}

/// One value checked against its limits.
struct Reading {
    metric: Metric,
    subject: String,
    value: f64,
    limit: Limit,
    hyst: f64,
}

fn readings_point(p: &Point, t: &Thresholds) -> Vec<Reading> {
    let mut r = Vec::new();
    let mut add = |metric, subject: &str, v: Option<f64>, limit, hyst| {
        if let Some(value) = v.filter(|v| v.is_finite()) {
            r.push(Reading {
                metric,
                subject: subject.to_string(),
                value,
                limit,
                hyst,
            });
        }
    };
    add(Metric::Cpu, "", p.cpu, t.cpu, t.hysteresis_pct);
    add(Metric::Mem, "", p.mem_pct, t.mem, t.hysteresis_pct);
    add(Metric::Swap, "", p.swap_pct, t.swap, t.hysteresis_pct);
    add(Metric::Disk, "", p.max_disk_pct, t.disk, t.hysteresis_pct);
    add(
        Metric::Load,
        "",
        p.load_per_core(),
        t.load_per_core,
        t.hysteresis_load,
    );
    r
}

fn readings_metrics(m: &Metrics, t: &Thresholds) -> Vec<Reading> {
    let p = m.point();
    let mut r: Vec<Reading> = readings_point(&p, t)
        .into_iter()
        .filter(|x| x.metric != Metric::Disk)
        .collect();
    for d in &m.disks {
        if d.pct.is_finite() {
            r.push(Reading {
                metric: Metric::Disk,
                subject: d.mount.clone(),
                value: d.pct,
                limit: t.disk,
                hyst: t.hysteresis_pct,
            });
        }
    }
    r
}

fn raw_level(v: f64, l: Limit) -> Option<Level> {
    if v >= l.crit {
        Some(Level::Crit)
    } else if v >= l.warn {
        Some(Level::Warn)
    } else {
        None
    }
}

fn make_alert(r: &Reading, level: Level) -> Alert {
    let threshold = match level {
        Level::Warn => r.limit.warn,
        Level::Crit => r.limit.crit,
    };
    let what = if r.subject.is_empty() {
        r.metric.label().to_string()
    } else {
        format!("{} {}", r.metric.label(), r.subject)
    };
    let (v, th) = if r.metric == Metric::Load {
        (format!("{:.2}", r.value), format!("{threshold:.2}"))
    } else {
        (format!("{:.1}%", r.value), format!("{threshold:.0}%"))
    };
    let lv = match level {
        Level::Warn => "warning",
        Level::Crit => "critical",
    };
    Alert {
        metric: r.metric,
        subject: r.subject.clone(),
        level,
        value: r.value,
        threshold,
        message: format!("{what} {lv}: {v} (limit {th})"),
    }
}

fn evaluate_readings(r: &[Reading]) -> Vec<Alert> {
    r.iter()
        .filter_map(|x| raw_level(x.value, x.limit).map(|l| make_alert(x, l)))
        .collect()
}

/// Stateless check of a history point (disk uses the fullest mount).
pub fn evaluate(p: &Point, t: &Thresholds) -> Vec<Alert> {
    evaluate_readings(&readings_point(p, t))
}

/// Stateless check of metrics (one disk alert per mount).
pub fn evaluate_metrics(m: &Metrics, t: &Thresholds) -> Vec<Alert> {
    evaluate_readings(&readings_metrics(m, t))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AlertEvent {
    /// A new alert, or a level change (warn ↔ crit).
    Raised(Alert),
    Cleared {
        metric: Metric,
        subject: String,
        value: Option<f64>,
    },
}

/// Turns readings into state changes: an alert is reported once when it is
/// raised or changes level, and once when it clears. A level is only left
/// downwards when the value drops `hysteresis` below its limit, so a value
/// hovering around a limit does not flap. A metric that disappears (an
/// unmounted disk) clears.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AlertTracker {
    active: Vec<(Metric, String, Level)>,
}

impl AlertTracker {
    pub fn new() -> AlertTracker {
        AlertTracker::default()
    }

    /// Currently active alerts as `(metric, subject, level)`.
    pub fn active(&self) -> &[(Metric, String, Level)] {
        &self.active
    }

    pub fn update_point(&mut self, p: &Point, t: &Thresholds) -> Vec<AlertEvent> {
        self.update(readings_point(p, t))
    }

    pub fn update_metrics(&mut self, m: &Metrics, t: &Thresholds) -> Vec<AlertEvent> {
        self.update(readings_metrics(m, t))
    }

    fn update(&mut self, readings: Vec<Reading>) -> Vec<AlertEvent> {
        let mut events = Vec::new();
        let mut next: Vec<(Metric, String, Level)> = Vec::new();
        for r in &readings {
            let cur = self
                .active
                .iter()
                .find(|(m, s, _)| *m == r.metric && *s == r.subject)
                .map(|a| a.2);
            let raw = raw_level(r.value, r.limit);
            let level = match (cur, raw) {
                (None, raw) => raw,
                (Some(c), Some(n)) if n >= c => Some(n),
                (Some(Level::Crit), _) if r.value >= r.limit.crit - r.hyst => Some(Level::Crit),
                (Some(_), Some(n)) => Some(n),
                (Some(_), None) if r.value >= r.limit.warn - r.hyst => Some(Level::Warn),
                (Some(_), None) => None,
            };
            if level != cur {
                match level {
                    Some(l) => events.push(AlertEvent::Raised(make_alert(r, l))),
                    None => events.push(AlertEvent::Cleared {
                        metric: r.metric,
                        subject: r.subject.clone(),
                        value: Some(r.value),
                    }),
                }
            }
            if let Some(l) = level {
                next.push((r.metric, r.subject.clone(), l));
            }
        }
        for (m, s, _) in &self.active {
            if !readings.iter().any(|r| r.metric == *m && r.subject == *s) {
                events.push(AlertEvent::Cleared {
                    metric: *m,
                    subject: s.clone(),
                    value: None,
                });
            }
        }
        self.active = next;
        events
    }
}

/// A named group of monitored servers (saved session ids).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerGroup {
    pub id: String,
    pub name: String,
    pub servers: Vec<String>,
}

impl ServerGroup {
    pub fn contains(&self, server: &str) -> bool {
        self.servers.iter().any(|s| s == server)
    }

    pub fn add(&mut self, server: &str) {
        if !self.contains(server) {
            self.servers.push(server.to_string());
        }
    }

    pub fn remove(&mut self, server: &str) {
        self.servers.retain(|s| s != server);
    }
}

/// Side-by-side view of the latest point of several servers.
#[derive(Debug, Clone, PartialEq)]
pub struct CompareTable {
    pub headers: Vec<String>,
    /// First cell is the server name.
    pub rows: Vec<Vec<String>>,
    /// Per column (header index), the row index of the worst value.
    pub worst: Vec<Option<usize>>,
}

impl CompareTable {
    /// Plain text with aligned columns.
    pub fn to_text(&self) -> String {
        let cols = self.headers.len();
        let mut w = vec![0usize; cols];
        for row in std::iter::once(&self.headers).chain(&self.rows) {
            for (i, c) in row.iter().enumerate().take(cols) {
                w[i] = w[i].max(c.chars().count());
            }
        }
        let mut out = String::new();
        for row in std::iter::once(&self.headers).chain(&self.rows) {
            let cells: Vec<String> = row
                .iter()
                .enumerate()
                .take(cols)
                .map(|(i, c)| {
                    if i == 0 {
                        format!("{c:<width$}", width = w[i])
                    } else {
                        format!("{c:>width$}", width = w[i])
                    }
                })
                .collect();
            out.push_str(cells.join("  ").trim_end());
            out.push('\n');
        }
        out
    }
}

/// Human-readable bytes per second.
pub fn fmt_rate(bps: f64) -> String {
    let units = ["B/s", "KB/s", "MB/s", "GB/s", "TB/s"];
    let mut v = bps.max(0.0);
    let mut i = 0;
    while v >= 1024.0 && i + 1 < units.len() {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0} {}", units[i])
    } else {
        format!("{v:.1} {}", units[i])
    }
}

/// Build a comparison table; missing values show as `-`.
pub fn compare(points: &[(&str, &Point)]) -> CompareTable {
    let headers: Vec<String> = [
        "server",
        "cpu %",
        "mem %",
        "swap %",
        "load/core",
        "rx",
        "tx",
        "disk %",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let getters: [fn(&Point) -> Option<f64>; 7] = [
        |p| p.cpu,
        |p| p.mem_pct,
        |p| p.swap_pct,
        |p| p.load_per_core(),
        |p| p.rx_bps,
        |p| p.tx_bps,
        |p| p.max_disk_pct,
    ];
    let mut rows = Vec::new();
    for (name, p) in points {
        let mut row = vec![name.to_string()];
        for (i, g) in getters.iter().enumerate() {
            row.push(match g(p) {
                None => "-".to_string(),
                Some(v) if i == 3 => format!("{v:.2}"),
                Some(v) if i == 4 || i == 5 => fmt_rate(v),
                Some(v) => format!("{v:.1}"),
            });
        }
        rows.push(row);
    }
    let mut worst = vec![None];
    for g in &getters {
        let mut best: Option<(usize, f64)> = None;
        for (ri, (_, p)) in points.iter().enumerate() {
            if let Some(v) = g(p).filter(|v| v.is_finite())
                && best.is_none_or(|(_, b)| v > b)
            {
                best = Some((ri, v));
            }
        }
        worst.push(best.map(|b| b.0));
    }
    CompareTable {
        headers,
        rows,
        worst,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn t(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    const UBUNTU: &str = "Welcome to Ubuntu 22.04.3 LTS
@@facterm:uname
Linux web01 5.15.0-91-generic x86_64
@@facterm:stat
cpu  10000 500 3000 80000 1500 0 200 0 0 0
cpu0 5000 250 1500 40000 750 0 100 0 0 0
cpu1 5000 250 1500 40000 750 0 100 0 0 0
@@facterm:meminfo
MemTotal:        4018180 kB
MemFree:          214392 kB
MemAvailable:    2513672 kB
Buffers:          123456 kB
Cached:          2000000 kB
SwapCached:            0 kB
SwapTotal:       2097148 kB
SwapFree:        1048574 kB
@@facterm:loadavg
0.52 0.58 0.59 1/312 98765
@@facterm:uptime
86400.25 160000.00
@@facterm:nproc
2
@@facterm:df
Filesystem     1024-blocks     Used Available Capacity Mounted on
tmpfs               401820     1712    400108       1% /run
/dev/sda1         40581564 20290782  20290782      50% /
tmpfs              2009088        0   2009088       0% /dev/shm
/dev/loop0           65536    65536         0     100% /snap/core20/2015
/dev/sdb1        103081248 92773123  10308125      90% /var/lib/my data
overlay           40581564 20290782  20290782      50% /var/lib/docker/overlay2/abc/merged
@@facterm:netdev
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 9999999   12345    0    0    0     0          0         0  9999999   12345    0    0    0     0       0          0
  eth0: 1000000    2000    1    0    0     0          0         0   500000    1500    2    0    0     0       0          0
@@facterm:ps
    PID USER     %CPU %MEM   RSS COMMAND
   1234 www-data 45.5  3.2 131072 php-fpm8.1
      1 root      0.0  0.3 12000 systemd
    999 mysql    12.0 20.1 820000 mysqld
@@facterm:end
";

    #[test]
    fn parses_ubuntu() {
        let s = parse_sample(Os::Linux, UBUNTU, t(1000)).unwrap();
        assert_eq!(s.hostname, "web01");
        assert_eq!(s.kernel, "Linux 5.15.0-91-generic x86_64");
        assert_eq!(s.cpu_count, 2);
        assert_eq!(s.cpu_per.len(), 2);
        assert_eq!(
            s.cpu_total,
            Some(CpuTimes {
                total: 95200,
                idle: 81500
            })
        );
        assert_eq!(s.mem_total, 4018180 * 1024);
        assert_eq!(s.mem_available, 2513672 * 1024);
        assert_eq!(s.mem_used, (4018180 - 2513672) * 1024);
        assert_eq!(s.swap_used, (2097148 - 1048574) * 1024);
        assert_eq!(s.load, Some([0.52, 0.58, 0.59]));
        assert_eq!(s.uptime_secs, Some(86400.25));
        let mounts: Vec<&str> = s.disks.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/var/lib/my data"]);
        assert!((s.disks[1].pct - 90.0).abs() < 0.1);
        assert_eq!(s.net.len(), 1);
        assert_eq!(s.net[0].name, "eth0");
        assert_eq!(s.net[0].tx_bytes, 500000);
        assert_eq!(s.net[0].rx_errs, 1);
        assert_eq!(s.net[0].tx_errs, 2);
        assert_eq!(s.processes[0].command, "php-fpm8.1");
        assert_eq!(s.processes[1].user, "mysql");
        assert_eq!(s.processes[1].rss_kb, Some(820000));
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    }

    #[test]
    fn centos6_without_memavailable_and_no_swap() {
        let out = "@@facterm:uname
Linux old-box 2.6.32-754.el6.x86_64 x86_64
@@facterm:stat
cpu  100 0 100 800
@@facterm:meminfo
MemTotal:        1000000 kB
MemFree:          100000 kB
Buffers:           50000 kB
Cached:           250000 kB
SwapTotal:             0 kB
SwapFree:              0 kB
@@facterm:loadavg
0.00 0.01 0.05 1/100 200
@@facterm:uptime
100.00 90.00
@@facterm:nproc
@@facterm:df
Filesystem 1024-blocks Used Available Capacity Mounted on
/dev/mapper/vg-root 10000 5000 5000 50% /
@@facterm:netdev
Inter-|   Receive |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
  eth0:12345 10 0 0 0 0 0 0 54321 10 0 0 0 0 0 0
@@facterm:ps
@@facterm:end
";
        let s = parse_sample(Os::Linux, out, t(0)).unwrap();
        assert_eq!(s.mem_available, 400000 * 1024);
        assert_eq!(s.mem_pct().map(|v| v.round()), Some(60.0));
        assert_eq!(s.swap_total, 0);
        assert_eq!(s.swap_pct(), None);
        // nproc missing: count of per-cpu lines, at least 1.
        assert_eq!(s.cpu_count, 1);
        // Old kernels: no space after the colon.
        assert_eq!(s.net[0].rx_bytes, 12345);
        assert_eq!(s.net[0].tx_bytes, 54321);
        let m = Metrics::single(&s);
        assert!(evaluate(&m.point(), &Thresholds::default()).is_empty());
    }

    #[test]
    fn alpine_busybox_ps() {
        let out = "@@facterm:uname
Linux alpine 6.6.7-0-lts x86_64
@@facterm:meminfo
MemTotal: 500000 kB
MemAvailable: 250000 kB
@@facterm:ps
PID   USER     RSS  COMMAND
    1 root      1.2m init
  300 nginx      12m nginx: worker process
  250 root      900 crond
@@facterm:end
";
        let s = parse_sample(Os::Linux, out, t(0)).unwrap();
        assert_eq!(s.processes.len(), 3);
        assert_eq!(s.processes[0].command, "nginx: worker process");
        assert_eq!(s.processes[0].rss_kb, Some(12 * 1024));
        assert_eq!(s.processes[2].rss_kb, Some(900));
        assert_eq!(s.processes[0].cpu_pct, None);
        // Missing sections give warnings, not errors.
        assert!(s.warnings.iter().any(|w| w.contains("df")));

        let plain = "@@facterm:uname\nLinux bb 5.10 armv7l\n@@facterm:ps\nPID   USER     TIME  COMMAND\n    1 root      0:01 /sbin/init\n";
        let s = parse_sample(Os::Linux, plain, t(0)).unwrap();
        assert_eq!(s.processes[0].command, "/sbin/init");
        assert!(s.warnings.iter().any(|w| w.contains("cut short")));
    }

    #[test]
    fn many_disks() {
        let mut df = String::from(
            "@@facterm:uname\nLinux nas 6.1 x86_64\n@@facterm:df\nFilesystem 1024-blocks Used Available Capacity Mounted on\n",
        );
        for i in 0..40 {
            df.push_str(&format!(
                "/dev/sd{} 1000 {} {} {}% /srv/d{i}\n",
                (b'a' + (i % 26) as u8) as char,
                i * 20,
                1000 - i * 20,
                i * 2
            ));
        }
        df.push_str("devtmpfs 100 0 100 0% /dev\n//nas/share 5000 4900 100 98% /mnt/share\n");
        let s = parse_sample(Os::Linux, &df, t(0)).unwrap();
        assert_eq!(s.disks.len(), 41);
        assert_eq!(s.max_disk_pct(), Some(98.0));
        assert_eq!(s.disks[40].fs, "//nas/share");
    }

    const MACOS: &str = "@@facterm:uname
Darwin mbp.local 23.2.0 arm64
@@facterm:now
1700003600
@@facterm:sysctl
hw.ncpu: 8
hw.memsize: 17179869184
vm.loadavg: { 2.10 1.95 1.80 }
kern.boottime: { sec = 1700000000, usec = 123456 } Tue Nov 14 22:13:20 2023
vm.swapusage: total = 2048.00M  used = 1024.00M  free = 1024.00M  (encrypted)
@@facterm:vmstat
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                               12345.
Pages active:                            300000.
Pages inactive:                          290000.
Pages speculative:                         5000.
Pages wired down:                        100000.
\"Translation faults\":                 123456789.
Pages occupied by compressor:             50000.
@@facterm:df
Filesystem     1024-blocks      Used Available Capacity  Mounted on
/dev/disk3s1s1   482797652  10173328 247035236     4%    /
devfs                  204       204         0   100%    /dev
/dev/disk3s6     482797652   2097172 247035236     1%    /System/Volumes/VM
/dev/disk3s5     482797652 220000000 247035236    48%    /System/Volumes/Data
map auto_home            0         0         0   100%    /System/Volumes/Data/home
@@facterm:netstat
Name       Mtu   Network       Address            Ipkts Ierrs     Ibytes    Opkts Oerrs     Obytes  Coll
lo0        16384 <Link#1>                       500000     0  100000000   500000     0  100000000     0
en0        1500  <Link#11>   a4:83:e7:11:22:33  2000000     3 2500000000  1000000     0  300000000     0
en0        1500  192.168.1     192.168.1.20    2000000     - 2500000000  1000000     -  300000000     -
utun0      1380  <Link#20>                          10     0       1000       12     0       2000     0
@@facterm:pscpu
 25.0
 10.5
  4.5
@@facterm:ps
  PID USER             %CPU %MEM      RSS COMM
  501 wss              25.0  2.1   350000 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome
   99 root             10.5  0.5    80000 /usr/sbin/mDNSResponder
@@facterm:end
";

    #[test]
    fn parses_macos() {
        let s = parse_sample(Os::Darwin, MACOS, t(0)).unwrap();
        assert_eq!(s.hostname, "mbp.local");
        assert_eq!(s.cpu_count, 8);
        assert_eq!(s.uptime_secs, Some(3600.0));
        assert_eq!(s.load, Some([2.10, 1.95, 1.80]));
        assert_eq!(s.mem_total, 17179869184);
        assert_eq!(s.mem_used, 450000 * 16384);
        assert_eq!(s.swap_total, 2048 * 1024 * 1024);
        assert_eq!(s.swap_used, 1024 * 1024 * 1024);
        assert_eq!(s.cpu_pct_instant, Some(5.0));
        let mounts: Vec<&str> = s.disks.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/System/Volumes/Data"]);
        let names: Vec<&str> = s.net.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["en0", "utun0"]);
        assert_eq!(s.net[0].rx_bytes, 2500000000);
        assert_eq!(s.net[0].rx_errs, 3);
        assert_eq!(s.net[1].tx_bytes, 2000);
        assert!(s.processes[0].command.ends_with("Google Chrome"));
        assert_eq!(Metrics::single(&s).cpu_pct, Some(5.0));
    }

    #[test]
    fn parses_freebsd() {
        let out = "@@facterm:uname
FreeBSD fbsd 14.0-RELEASE amd64
@@facterm:now
1700000100
@@facterm:sysctl
hw.ncpu: 2
hw.physmem: 2147483648
vm.loadavg: { 0.10 0.20 0.30 }
kern.boottime: { sec = 1700000000, usec = 0 } Tue Nov 14 22:13:20 2023
kern.cp_time: 100 0 50 10 840
kern.cp_times: 50 0 25 5 420 50 0 25 5 420
vm.stats.vm.v_page_size: 4096
vm.stats.vm.v_free_count: 100000
vm.stats.vm.v_inactive_count: 50000
@@facterm:swapinfo
Device          1K-blocks     Used    Avail Capacity
/dev/ada0p3       2097152   524288  1572864    25%
@@facterm:end
";
        let s = parse_sample(Os::FreeBsd, out, t(0)).unwrap();
        assert_eq!(s.uptime_secs, Some(100.0));
        assert_eq!(
            s.cpu_total,
            Some(CpuTimes {
                total: 1000,
                idle: 840
            })
        );
        assert_eq!(s.cpu_per.len(), 2);
        assert_eq!(s.mem_available, 150000 * 4096);
        assert_eq!(s.swap_pct(), Some(25.0));
    }

    #[test]
    fn rejects_garbage_without_panicking() {
        assert!(parse_sample(Os::Linux, "", t(0)).is_err());
        assert!(parse_sample(Os::Linux, "bash: sh: not found", t(0)).is_err());
        let junk = "@@facterm:stat\ncpu x y\ncpu0\n@@facterm:netdev\n:::\neth0: 1 2\n@@facterm:df\n100% 100%\n@@facterm:ps\nPID\n";
        let _ = parse_sample(Os::Linux, junk, t(0));
        let _ = parse_sample(Os::Darwin, junk, t(0));
        let _ = parse_sample(
            Os::FreeBsd,
            "@@facterm:netstat\nName Address\nx y <Link#1>\n",
            t(0),
        );
        assert_eq!(probe_for("Darwin\n"), DARWIN_PROBE);
        assert_eq!(probe_for("FreeBSD"), FREEBSD_PROBE);
        assert_eq!(probe_for("Linux"), LINUX_PROBE);
        for p in [LINUX_PROBE, DARWIN_PROBE, FREEBSD_PROBE] {
            // The probe is wrapped in single quotes; none may appear inside.
            let inner = &p[7..p.len() - 1];
            assert!(!inner.contains('\''));
            assert!(!p.contains("sudo") && !p.contains(" rm "));
            // Only redirections to /dev/null: nothing is written.
            assert!(!p.replace(">/dev/null", "").replace(">&1", "").contains('>'));
        }
    }

    fn linux(at: u64, uptime: f64, cpu: (u64, u64), rx: u64, tx: u64) -> Sample {
        let mut s = Sample::empty(Os::Linux, t(at));
        s.uptime_secs = Some(uptime);
        s.cpu_total = Some(CpuTimes {
            total: cpu.0,
            idle: cpu.1,
        });
        s.cpu_count = 4;
        s.net = vec![NetIf {
            name: "eth0".into(),
            rx_bytes: rx,
            tx_bytes: tx,
            rx_errs: 0,
            tx_errs: 0,
        }];
        s
    }

    #[test]
    fn rates_and_cpu() {
        let a = linux(100, 1000.0, (1000, 800), 1_000, 2_000);
        let b = linux(110, 1010.0, (2000, 1550), 11_000, 2_000);
        let m = Metrics::from_pair(&a, &b);
        assert_eq!(m.cpu_pct, Some(25.0));
        assert_eq!(m.net[0].rx_bps, 1000.0);
        assert_eq!(m.net[0].tx_bps, 0.0);
        assert!(!m.rebooted);
    }

    #[test]
    fn counter_wrap_and_reset() {
        // 32-bit wrap: 4294967000 -> 704 is +1000 bytes.
        let a = linux(0, 10.0, (0, 0), 4_294_967_000, 0);
        let b = linux(10, 20.0, (0, 0), 704, 0);
        let m = Metrics::from_pair(&a, &b);
        assert_eq!(m.net[0].rx_bps, 100.0);
        assert!(!m.net[0].reset);
        // 64-bit counter going backwards: reset, never negative.
        let a = linux(0, 10.0, (0, 0), 10_000_000_000, 5);
        let b = linux(10, 20.0, (0, 0), 50, 9);
        let m = Metrics::from_pair(&a, &b);
        assert!(m.net[0].reset);
        assert_eq!((m.net[0].rx_bps, m.net[0].tx_bps), (0.0, 0.0));
    }

    #[test]
    fn reboot_resets_rates() {
        let a = linux(0, 50_000.0, (900_000, 800_000), 9_000_000, 9_000_000);
        let b = linux(60, 30.0, (1000, 900), 1000, 1000);
        let m = Metrics::from_pair(&a, &b);
        assert!(m.rebooted);
        assert_eq!(m.cpu_pct, None);
        assert!(m.net.is_empty());
        let p = m.point();
        assert_eq!(p.rx_bps, None);
    }

    fn point(cpu: f64) -> Point {
        Point {
            at: t(0),
            cpu: Some(cpu),
            mem_pct: Some(10.0),
            swap_pct: None,
            load1: Some(0.5),
            cpu_count: 4,
            rx_bps: None,
            tx_bps: None,
            max_disk_pct: Some(40.0),
        }
    }

    #[test]
    fn alerts_with_hysteresis() {
        let th = Thresholds::default();
        let mut tr = AlertTracker::new();
        assert!(tr.update_point(&point(50.0), &th).is_empty());
        let ev = tr.update_point(&point(86.0), &th);
        assert!(
            matches!(&ev[..], [AlertEvent::Raised(a)] if a.level == Level::Warn && a.metric == Metric::Cpu)
        );
        // Still above: no repeat.
        assert!(tr.update_point(&point(88.0), &th).is_empty());
        // Below the limit but within hysteresis: stays raised.
        assert!(tr.update_point(&point(82.0), &th).is_empty());
        // Escalate.
        let ev = tr.update_point(&point(97.0), &th);
        assert!(matches!(&ev[..], [AlertEvent::Raised(a)] if a.level == Level::Crit));
        // 92 is within 5 of 95: still crit.
        assert!(tr.update_point(&point(92.0), &th).is_empty());
        // 89: drops to warn.
        let ev = tr.update_point(&point(89.0), &th);
        assert!(matches!(&ev[..], [AlertEvent::Raised(a)] if a.level == Level::Warn));
        // 79 clears once.
        let ev = tr.update_point(&point(79.0), &th);
        assert!(matches!(
            &ev[..],
            [AlertEvent::Cleared {
                metric: Metric::Cpu,
                ..
            }]
        ));
        assert!(tr.update_point(&point(79.0), &th).is_empty());
        assert!(tr.active().is_empty());
        // Straight from 0 to crit to clear.
        let ev = tr.update_point(&point(99.0), &th);
        assert!(matches!(&ev[..], [AlertEvent::Raised(a)] if a.level == Level::Crit));
        let ev = tr.update_point(&point(10.0), &th);
        assert!(matches!(&ev[..], [AlertEvent::Cleared { .. }]));
    }

    #[test]
    fn per_disk_alerts_and_disappearing_mount() {
        let th = Thresholds::default();
        let mut m = Metrics::single(&Sample::empty(Os::Linux, t(0)));
        m.disks = vec![
            DiskUse {
                mount: "/".into(),
                pct: 50.0,
            },
            DiskUse {
                mount: "/data".into(),
                pct: 96.0,
            },
        ];
        let alerts = evaluate_metrics(&m, &th);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].subject, "/data");
        assert_eq!(alerts[0].threshold, 95.0);
        assert!(alerts[0].message.contains("/data"));
        let mut tr = AlertTracker::new();
        assert_eq!(tr.update_metrics(&m, &th).len(), 1);
        m.disks.pop();
        let ev = tr.update_metrics(&m, &th);
        assert!(matches!(&ev[..], [AlertEvent::Cleared { value: None, .. }]));
    }

    #[test]
    fn load_per_core_alert() {
        let mut p = point(10.0);
        p.load1 = Some(8.0); // 2.0 per core on 4 cpus
        let a = evaluate(&p, &Thresholds::default());
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].metric, Metric::Load);
        assert_eq!(a[0].level, Level::Warn);
    }

    #[test]
    fn history_ring_and_csv() {
        let mut h = History::new(3);
        for i in 0..5 {
            let mut p = point(i as f64);
            p.at = t(1_700_000_000 + i);
            h.push(p);
        }
        assert_eq!(h.len(), 3);
        assert_eq!(h.iter().next().unwrap().cpu, Some(2.0));
        let csv = h.export_csv();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with("time,unix,cpu_pct"));
        assert_eq!(
            lines[1],
            "2023-11-14T22:13:22Z,1700000002,2.00,10.00,,0.50,4,,,40.00"
        );
        h.set_capacity(1);
        assert_eq!(h.len(), 1);
        assert_eq!(History::default().capacity(), 720);
    }

    #[test]
    fn compare_table() {
        let a = point(20.0);
        let mut b = point(70.0);
        b.rx_bps = Some(2048.0);
        b.max_disk_pct = None;
        let t = compare(&[("web01", &a), ("db01", &b)]);
        assert_eq!(t.rows[0][0], "web01");
        assert_eq!(t.rows[1][1], "70.0");
        assert_eq!(t.rows[1][5], "2.0 KB/s");
        assert_eq!(t.rows[1][7], "-");
        assert_eq!(t.worst[1], Some(1));
        assert_eq!(t.worst[7], Some(0));
        assert!(t.to_text().lines().count() == 3);
        let mut g = ServerGroup::default();
        g.add("s1");
        g.add("s1");
        assert_eq!(g.servers.len(), 1);
    }
}
