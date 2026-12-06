//! Turn a saved profile into a running transport: credentials from the secret
//! store, jump hosts resolved from the library, known hosts persisted.

use facterm_core::known_hosts::{HostCheck, KnownHosts};
use facterm_core::library::Library;
use facterm_core::profile::{SessionKind, SessionProfile, SshProfile};
use facterm_core::secrets::{Secret, SecretStore, secret_key};
use facterm_core::store::{LoadOutcome, Store};
use facterm_core::transport::Transport;
use facterm_transports::local::LocalTransport;
use facterm_transports::sim::{SharedVfs, SimTransport, cisco::CiscoCli, linux::LinuxShell};
use facterm_transports::ssh::{HostKeys, SshConfig, SshTarget, SshTransport};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// Known hosts shared by every SSH session, saved on each change.
pub struct KnownHostsFile {
    pub hosts: Mutex<KnownHosts>,
    store: Store,
    writable: bool,
}

impl KnownHostsFile {
    pub fn load(store: Store) -> (KnownHostsFile, Option<String>) {
        let (hosts, writable, notice) = match store.load::<KnownHosts>(KnownHosts::FILE) {
            LoadOutcome::Loaded(k) | LoadOutcome::Missing(k) => (k, true, None),
            LoadOutcome::Recovered { value, moved_to } => (
                value,
                true,
                Some(format!(
                    "Known hosts could not be read and were moved to {}.",
                    moved_to.display()
                )),
            ),
            LoadOutcome::Failed { value, error } => (
                value,
                false,
                Some(format!(
                    "Known hosts could not be read ({error}); new host keys will not be remembered this time."
                )),
            ),
        };
        (
            KnownHostsFile {
                hosts: Mutex::new(hosts),
                store,
                writable,
            },
            notice,
        )
    }

    pub fn save(&self) {
        if self.writable {
            let _ = self.store.save(KnownHosts::FILE, &*self.hosts.lock());
        }
    }

    pub fn remove(&self, host: &str, port: u16) {
        if self.hosts.lock().remove(host, port) {
            self.save();
        }
    }
}

impl HostKeys for KnownHostsFile {
    fn check(&self, host: &str, port: u16, fp: &str) -> HostCheck {
        self.hosts.lock().check(host, port, fp)
    }

    fn trust(&self, host: &str, port: u16, alg: &str, fp: &str) {
        self.hosts.lock().trust(host, port, alg, fp);
        self.save();
    }
}

pub struct ConnectDeps<'a> {
    pub library: &'a Library,
    pub secrets: &'a dyn SecretStore,
    pub host_keys: Arc<dyn HostKeys>,
    pub sims: &'a SimStore,
    pub host_key_policy: facterm_core::known_hosts::HostKeyPolicy,
}

/// One simulated filesystem per profile id, kept for the app's lifetime so
/// a reconnect finds the files where they were left (§10.16).
#[derive(Clone, Default)]
pub struct SimStore(Arc<Mutex<HashMap<String, SharedVfs>>>);

impl SimStore {
    pub fn vfs_for(&self, profile_id: &str, name: &str, host: &str, user: &str) -> SharedVfs {
        self.0
            .lock()
            .entry(profile_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(LinuxShell::seed(name, host, user))))
            .clone()
    }
}

fn target(p: &SessionProfile, s: &SshProfile, secrets: &dyn SecretStore) -> SshTarget {
    let get = |w| secrets.get(&secret_key(&p.id, w)).ok().flatten();
    SshTarget {
        name: p.name.clone(),
        host: s.host.trim().to_string(),
        port: s.port,
        username: s.username.trim().to_string(),
        auth: s.auth,
        key_path: s.key_path.clone(),
        password: get(Secret::Password),
        passphrase: get(Secret::Passphrase),
        legacy: s.legacy_algorithms,
    }
}

/// A profile's proxy with its password from the secret store.
pub fn proxy_target(
    profile_id: &str,
    cfg: &facterm_core::profile::ProxyConfig,
    secrets: &dyn SecretStore,
) -> facterm_transports::proxy::ProxyTarget {
    facterm_transports::proxy::ProxyTarget {
        kind: cfg.kind,
        host: cfg.host.trim().to_string(),
        port: cfg.port,
        username: cfg.username.clone(),
        password: secrets
            .get(&secret_key(profile_id, Secret::ProxyPassword))
            .ok()
            .flatten(),
        command: cfg.command.clone(),
    }
}

/// The SSH settings of a saved SSH session: jump hosts resolved from the
/// library, secrets from the store, forwards and options from the profile.
pub fn ssh_config(p: &SessionProfile, d: &ConnectDeps) -> Result<SshConfig, String> {
    let s = p
        .ssh()
        .ok_or_else(|| format!("“{}” is not an SSH session.", p.name))?;
    if s.host.trim().is_empty() {
        return Err(format!("“{}” has no host address.", p.name));
    }
    let mut jumps = Vec::new();
    for j in &s.jumps {
        if *j == p.id {
            return Err("A session cannot be its own jump host.".into());
        }
        let jp = d.library.get(j).ok_or_else(|| {
            format!(
                "“{}” uses a jump host session that was deleted. Edit it to choose another jump host.",
                p.name
            )
        })?;
        let js = jp
            .ssh()
            .ok_or_else(|| format!("Jump host “{}” is not an SSH session.", jp.name))?;
        jumps.push(target(jp, js, d.secrets));
    }
    let mut cfg = SshConfig::new(target(p, s, d.secrets));
    cfg.jumps = jumps;
    cfg.keepalive = Duration::from_secs(u64::from(s.keepalive_secs));
    if s.keepalive_count_max > 0 {
        cfg.keepalive_max = s.keepalive_count_max as usize;
    }
    cfg.proxy = s
        .proxy
        .as_ref()
        .map(|pc| proxy_target(&p.id, pc, d.secrets));
    cfg.forwards = s.forwards.clone();
    cfg.agent_forwarding = s.agent_forwarding;
    cfg.compression = s.compression;
    cfg.host_key_policy = d.host_key_policy;
    Ok(cfg)
}

pub fn transport_for(p: &SessionProfile, d: &ConnectDeps) -> Result<Box<dyn Transport>, String> {
    match &p.kind {
        SessionKind::Local { shell } => Ok(Box::new(LocalTransport::new(shell.clone()))),
        SessionKind::Unsupported { kind_name, .. } => Err(format!(
            "This imported {kind_name} session cannot be opened by facterm."
        )),
        SessionKind::Rdp(_) | SessionKind::Vnc(_) | SessionKind::Web(_) => Err(format!(
            "{} sessions open in a remote-desktop viewer or the browser, not in a terminal.",
            p.type_label()
        )),
        SessionKind::Sim {
            flavor,
            host,
            username,
        } => {
            let interp: Box<dyn facterm_transports::sim::Interpreter> = match flavor {
                facterm_core::profile::SimFlavor::Linux => {
                    let vfs = d.sims.vfs_for(&p.id, &p.name, host, username);
                    Box::new(LinuxShell::new(&p.name, host, username, vfs))
                }
                facterm_core::profile::SimFlavor::Cisco => Box::new(CiscoCli::new(&p.name, host)),
            };
            Ok(Box::new(SimTransport::new(interp, username)))
        }
        SessionKind::Telnet(t) => {
            if t.host.trim().is_empty() {
                return Err(format!("“{}” has no host address.", p.name));
            }
            let mut cfg = facterm_transports::telnet::TelnetConfig::new(t.host.trim(), t.port);
            cfg.newline = t.newline;
            cfg.keepalive = Duration::from_secs(u64::from(t.keepalive_secs));
            cfg.proxy = t
                .proxy
                .as_ref()
                .map(|pc| proxy_target(&p.id, pc, d.secrets));
            Ok(Box::new(facterm_transports::telnet::TelnetTransport::new(
                cfg,
            )))
        }
        SessionKind::Serial(sp) => {
            let port = sp
                .port
                .clone()
                .filter(|p| !p.trim().is_empty())
                .ok_or_else(|| "Choose a serial port first.".to_string())?;
            Ok(Box::new(facterm_transports::serial::SerialTransport::new(
                facterm_transports::serial::SerialConfig {
                    port,
                    baud: sp.baud,
                    data_bits: sp.data_bits,
                    stop_bits: sp.stop_bits,
                    parity: sp.parity,
                    flow: sp.flow,
                },
            )))
        }
        SessionKind::Ssh(_) => Ok(Box::new(SshTransport::new(
            ssh_config(p, d)?,
            d.host_keys.clone(),
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use facterm_core::profile::SimFlavor;
    use facterm_core::secrets::MemoryStore;

    fn deps<'a>(lib: &'a Library, secrets: &'a MemoryStore) -> ConnectDeps<'a> {
        let dir = std::env::temp_dir();
        static SIMS: std::sync::OnceLock<SimStore> = std::sync::OnceLock::new();
        ConnectDeps {
            library: lib,
            secrets,
            host_keys: Arc::new(KnownHostsFile::load(Store::new(dir)).0),
            sims: SIMS.get_or_init(SimStore::default),
            host_key_policy: Default::default(),
        }
    }

    fn ssh(id: &str, jumps: &[&str]) -> SessionProfile {
        SessionProfile {
            id: id.into(),
            name: id.into(),
            folder: String::new(),
            color: None,
            kind: SessionKind::Ssh(SshProfile {
                host: "10.0.0.1".into(),
                username: "u".into(),
                jumps: jumps.iter().map(|s| s.to_string()).collect(),
                ..SshProfile::default()
            }),
            ..Default::default()
        }
    }

    fn err(r: Result<Box<dyn Transport>, String>) -> String {
        match r {
            Ok(_) => panic!("expected an error"),
            Err(e) => e,
        }
    }

    #[test]
    fn transport_for_missing_jump_is_error() {
        let lib = Library::default();
        let m = MemoryStore::default();
        let e = err(transport_for(&ssh("t", &["gone"]), &deps(&lib, &m)));
        assert_eq!(
            e,
            "“t” uses a jump host session that was deleted. Edit it to choose another jump host."
        );
    }

    #[test]
    fn transport_for_self_jump_is_error() {
        let lib = Library::default();
        let m = MemoryStore::default();
        let e = err(transport_for(&ssh("t", &["t"]), &deps(&lib, &m)));
        assert!(e.contains("its own jump host"), "{e}");
    }

    #[test]
    fn transport_for_sims() {
        let lib = Library::default();
        let m = MemoryStore::default();
        for flavor in [SimFlavor::Cisco, SimFlavor::Linux] {
            let p = SessionProfile {
                id: "s".into(),
                name: "s".into(),
                folder: String::new(),
                color: None,
                kind: SessionKind::Sim {
                    flavor,
                    host: String::new(),
                    username: String::new(),
                },
                ..Default::default()
            };
            assert!(transport_for(&p, &deps(&lib, &m)).is_ok());
        }
    }

    #[test]
    fn transport_for_unsupported_is_clear_error() {
        let lib = Library::default();
        let m = MemoryStore::default();
        let p = SessionProfile {
            id: "u".into(),
            name: "rdp".into(),
            folder: String::new(),
            color: None,
            kind: SessionKind::Unsupported {
                kind_name: "RDP".into(),
                host: "h".into(),
                port: 3389,
                username: String::new(),
            },
            ..Default::default()
        };
        assert_eq!(
            err(transport_for(&p, &deps(&lib, &m))),
            "This imported RDP session cannot be opened by facterm."
        );
    }

    #[test]
    fn vfs_survives_reconnect() {
        let sims = SimStore::default();
        let a = sims.vfs_for("p1", "web-01", "10.20.0.11", "admin");
        a.lock()
            .write("/tmp/left-here", b"x", "admin", 0o644, false)
            .unwrap();
        let b = sims.vfs_for("p1", "web-01", "10.20.0.11", "admin");
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(b.lock().read("/tmp/left-here").unwrap(), b"x");
        let other = sims.vfs_for("p2", "web-01", "10.20.0.11", "admin");
        assert!(other.lock().read("/tmp/left-here").is_err(), "per profile");
    }

    #[test]
    fn transport_for_ssh_and_local_build() {
        let mut lib = Library::default();
        lib.upsert(ssh("bastion", &[]));
        let m = MemoryStore::default();
        assert!(transport_for(&ssh("t", &["bastion"]), &deps(&lib, &m)).is_ok());
        assert!(transport_for(&SessionProfile::local_default(), &deps(&lib, &m)).is_ok());
        let mut empty = ssh("e", &[]);
        if let SessionKind::Ssh(s) = &mut empty.kind {
            s.host = "  ".into();
        }
        assert!(err(transport_for(&empty, &deps(&lib, &m))).contains("no host"));
    }

    #[test]
    fn transport_for_telnet_and_serial() {
        use facterm_core::profile::{SerialProfile, TelnetProfile};
        let lib = Library::default();
        let m = MemoryStore::default();
        let mk = |kind| SessionProfile {
            id: "x".into(),
            name: "x".into(),
            folder: String::new(),
            color: None,
            kind,
            ..Default::default()
        };
        assert!(
            transport_for(
                &mk(SessionKind::Telnet(TelnetProfile {
                    host: "h".into(),
                    ..TelnetProfile::default()
                })),
                &deps(&lib, &m)
            )
            .is_ok()
        );
        assert!(
            err(transport_for(
                &mk(SessionKind::Telnet(TelnetProfile::default())),
                &deps(&lib, &m)
            ))
            .contains("no host")
        );
        assert!(
            err(transport_for(
                &mk(SessionKind::Serial(SerialProfile::default())),
                &deps(&lib, &m)
            ))
            .contains("Choose a serial port")
        );
        assert!(
            transport_for(
                &mk(SessionKind::Serial(SerialProfile {
                    port: Some("COM3".into()),
                    ..SerialProfile::default()
                })),
                &deps(&lib, &m)
            )
            .is_ok()
        );
    }

    #[test]
    fn proxy_password_from_secrets() {
        use facterm_core::profile::{ProxyConfig, ProxyKind};
        use facterm_core::secrets::{Secret, SecretStore, secret_key};
        let m = MemoryStore::default();
        m.set(&secret_key("t", Secret::ProxyPassword), "pp")
            .unwrap();
        let cfg = ProxyConfig {
            kind: ProxyKind::Http,
            host: "proxy".into(),
            port: 3128,
            username: "u".into(),
            command: String::new(),
        };
        let pt = proxy_target("t", &cfg, &m);
        assert_eq!(pt.password.as_deref(), Some("pp"));
        assert_eq!(
            (pt.host.as_str(), pt.port, pt.kind),
            ("proxy", 3128, ProxyKind::Http)
        );
    }

    #[test]
    fn known_hosts_file_persists_trust() {
        let dir = tempfile::tempdir().unwrap();
        let (k, _) = KnownHostsFile::load(Store::new(dir.path().to_path_buf()));
        k.trust("h", 22, "ssh-ed25519", "SHA256:x");
        let (k2, _) = KnownHostsFile::load(Store::new(dir.path().to_path_buf()));
        assert_eq!(k2.check("h", 22, "SHA256:x"), HostCheck::Trusted);
        k2.remove("h", 22);
        let (k3, _) = KnownHostsFile::load(Store::new(dir.path().to_path_buf()));
        assert_eq!(k3.check("h", 22, "SHA256:x"), HostCheck::Unknown);
    }
}
