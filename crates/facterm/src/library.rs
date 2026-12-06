//! The app's session library: profiles in `sessions.json`, their secrets in
//! the secret store, and the one-time import from the Electron app.

use facterm_core::import::{ImportReport, netpet};
use facterm_core::known_hosts::KnownHosts;
use facterm_core::library::Library;
use facterm_core::profile::SessionProfile;
use facterm_core::secrets::{Secret, SecretStore, secret_key};
use facterm_core::store::{LoadOutcome, Store};
use std::path::Path;
use std::sync::Arc;

/// What to do with a stored secret when a profile is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretEdit {
    Keep,
    Set(String),
    Clear,
}

pub struct LibraryState {
    pub lib: Library,
    store: Store,
    pub secrets: Arc<dyn SecretStore>,
    /// False when `sessions.json` exists but could not be read.
    writable: bool,
    /// True when there was no `sessions.json` at load time.
    pub first_run: bool,
}

impl LibraryState {
    pub fn load(store: Store, secrets: Arc<dyn SecretStore>) -> (LibraryState, Option<String>) {
        let mut writable = true;
        let mut first_run = false;
        let (lib, notice) = match store.load::<Library>(Library::FILE) {
            LoadOutcome::Loaded(l) => (l, None),
            LoadOutcome::Missing(l) => {
                first_run = true;
                (l, None)
            }
            LoadOutcome::Recovered { value, moved_to } => (
                value,
                Some(format!(
                    "Your saved sessions could not be read and were moved to {}.",
                    moved_to.display()
                )),
            ),
            LoadOutcome::Failed { value, error } => {
                writable = false;
                (
                    value,
                    Some(format!(
                        "Your saved sessions could not be read ({error}). They were left untouched, and session changes will not be saved this time."
                    )),
                )
            }
        };
        (
            LibraryState {
                lib,
                store,
                secrets,
                writable,
                first_run,
            },
            notice,
        )
    }

    pub fn save(&self) -> Result<(), String> {
        if !self.writable {
            return Err(
                "Session changes are not being saved (the file could not be read at start).".into(),
            );
        }
        self.store
            .save(Library::FILE, &self.lib)
            .map_err(|e| format!("Could not save sessions: {e:#}"))
    }

    pub fn secret(&self, id: &str, which: Secret) -> Option<String> {
        self.secrets.get(&secret_key(id, which)).ok().flatten()
    }

    pub fn apply_secret(&self, id: &str, which: Secret, edit: SecretEdit) -> Result<(), String> {
        let key = secret_key(id, which);
        let r = match edit {
            SecretEdit::Keep => Ok(()),
            SecretEdit::Set(v) if v.is_empty() => self.secrets.delete(&key),
            SecretEdit::Set(v) => self.secrets.set(&key, &v),
            SecretEdit::Clear => self.secrets.delete(&key),
        };
        r.map_err(|e| {
            format!(
                "The {} could not be stored: {e}",
                match which {
                    Secret::Password => "password",
                    Secret::Passphrase => "key passphrase",
                    Secret::ProxyPassword => "proxy password",
                }
            )
        })
    }

    /// Save the profile, then its secrets. A secret failure still keeps the
    /// profile and is returned as the notice to show.
    pub fn save_profile(
        &mut self,
        p: SessionProfile,
        password: SecretEdit,
        passphrase: SecretEdit,
    ) -> Result<(), String> {
        let id = p.id.clone();
        self.lib.upsert(p);
        let saved = self.save();
        let secrets = self
            .apply_secret(&id, Secret::Password, password)
            .and(self.apply_secret(&id, Secret::Passphrase, passphrase));
        saved.and(secrets)
    }

    /// On a fresh install with nothing imported, add the sample simulated
    /// devices (baseline §1.5) to a "Simulated Lab" folder and save.
    /// Returns whether it did.
    pub fn seed_if_fresh(&mut self) -> bool {
        if !self.first_run || !self.lib.profiles.is_empty() {
            return false;
        }
        use facterm_core::profile::{SessionKind, SimFlavor, TagColor};
        const FOLDER: &str = "Simulated Lab";
        self.lib.create_folder(FOLDER);
        for (name, host, flavor) in [
            ("web-01", "10.20.0.11", SimFlavor::Linux),
            ("db-01", "10.20.0.21", SimFlavor::Linux),
            ("core-sw-01", "10.20.0.2", SimFlavor::Cisco),
            ("edge-rtr-01", "10.20.0.1", SimFlavor::Cisco),
        ] {
            self.lib.upsert(SessionProfile {
                id: facterm_core::library::new_id(),
                name: name.into(),
                folder: FOLDER.into(),
                color: Some(TagColor::Amber),
                kind: SessionKind::Sim {
                    flavor,
                    host: host.into(),
                    username: if flavor == SimFlavor::Linux {
                        "admin"
                    } else {
                        "netops"
                    }
                    .into(),
                },
                ..Default::default()
            });
        }
        let _ = self.save();
        true
    }

    /// Names of saved sessions that hop through `id`.
    pub fn jump_dependents(&self, id: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .lib
            .profiles
            .iter()
            .filter(|p| p.ssh().is_some_and(|s| s.jumps.iter().any(|j| j == id)))
            .map(|p| p.name.clone())
            .collect();
        v.sort();
        v
    }

    /// Remove the profile and its secrets. Sessions that used it as a jump
    /// host keep the reference, so they fail with a clear message rather than
    /// silently connecting directly.
    pub fn delete_profile(&mut self, id: &str) -> Result<(), String> {
        self.lib.remove(id);
        let _ = self.secrets.delete(&secret_key(id, Secret::Password));
        let _ = self.secrets.delete(&secret_key(id, Secret::Passphrase));
        self.save()
    }

    /// Copy a profile (and its secrets) under a new id.
    pub fn duplicate(&mut self, id: &str) -> Result<Option<String>, String> {
        let new_id = facterm_core::library::new_id();
        if self.lib.duplicate(id, new_id.clone()).is_none() {
            return Ok(None);
        }
        for which in [Secret::Password, Secret::Passphrase] {
            if let Some(v) = self.secret(id, which) {
                let _ = self.secrets.set(&secret_key(&new_id, which), &v);
            }
        }
        self.save().map(|()| Some(new_id))
    }

    pub fn create_folder(&mut self, path: &str) -> Result<(), String> {
        self.lib.create_folder(path);
        self.save()
    }

    pub fn rename_folder(&mut self, from: &str, to: &str) -> Result<(), String> {
        self.lib.rename_folder(from, to);
        self.save()
    }

    pub fn delete_folder(&mut self, path: &str) -> Result<(), String> {
        self.lib.delete_folder(path);
        self.save()
    }

    pub fn move_profile(&mut self, id: &str, folder: &str) -> Result<(), String> {
        self.lib.move_profile(id, folder);
        self.save()
    }

    /// The library's current version of a pane's profile, else the snapshot.
    pub fn resolve(&self, snapshot: &SessionProfile) -> SessionProfile {
        self.lib
            .get(&snapshot.id)
            .cloned()
            .unwrap_or_else(|| snapshot.clone())
    }

    /// Run the Electron-app import from `file` and save everything it touched.
    pub fn import_netpet(
        &mut self,
        file: &Path,
        known: &mut KnownHosts,
    ) -> Result<ImportReport, String> {
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let value = netpet::decrypt(&bytes)?;
        let report = netpet::import(&value, &mut self.lib, self.secrets.as_ref(), known);
        self.save()?;
        Ok(report)
    }

    /// Saves what an importer decided: profiles (and their folders), then
    /// the secrets the user chose to import. Returns the report text.
    pub fn apply_import(
        &mut self,
        out: facterm_core::import::Outcome,
    ) -> Result<facterm_core::import::Report, String> {
        let mut report = out.report;
        for p in out.profiles {
            if !p.folder.is_empty() {
                self.lib.create_folder(&p.folder);
            }
            self.lib.upsert(p);
        }
        self.save()?;
        for (id, which, value) in out.secrets {
            if let Err(e) = self.apply_secret(&id, which, SecretEdit::Set(value)) {
                report.secrets_stored = report.secrets_stored.saturating_sub(1);
                report
                    .secrets_missing
                    .push(format!("a password could not be stored: {e}"));
            }
        }
        Ok(report)
    }
}

pub fn import_summary(r: &ImportReport) -> String {
    let mut s = match r.added {
        0 => "No new sessions to import from the previous facterm (Electron) app.".to_string(),
        1 => "Imported 1 session from the previous facterm (Electron) app.".to_string(),
        n => format!("Imported {n} sessions from the previous facterm (Electron) app."),
    };
    if r.skipped_existing > 0 {
        s.push_str(&format!(" {} already existed.", r.skipped_existing));
    }
    if !r.problems.is_empty() {
        s.push_str(&format!(" Notes: {}", r.problems.join(" ")));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use facterm_core::profile::{SessionKind, SshAuth, SshProfile};
    use facterm_core::secrets::{MemoryStore, SecretError, StoreKind};

    fn state(dir: &Path, secrets: Arc<dyn SecretStore>) -> LibraryState {
        LibraryState::load(Store::new(dir.to_path_buf()), secrets).0
    }

    fn ssh(id: &str, jumps: &[&str]) -> SessionProfile {
        SessionProfile {
            id: id.into(),
            name: format!("n-{id}"),
            folder: String::new(),
            color: None,
            kind: SessionKind::Ssh(SshProfile {
                host: "h".into(),
                username: "u".into(),
                auth: SshAuth::Password,
                jumps: jumps.iter().map(|s| s.to_string()).collect(),
                ..SshProfile::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn save_profile_puts_password_in_secrets_not_json() {
        let dir = tempfile::tempdir().unwrap();
        let mem = Arc::new(MemoryStore::default());
        let mut s = state(dir.path(), mem.clone());
        s.save_profile(
            ssh("a", &[]),
            SecretEdit::Set("hunter2".into()),
            SecretEdit::Keep,
        )
        .unwrap();
        let json = std::fs::read_to_string(dir.path().join("sessions.json")).unwrap();
        assert!(json.contains("n-a") && !json.contains("hunter2"));
        assert_eq!(s.secret("a", Secret::Password).as_deref(), Some("hunter2"));
        // Keep leaves it; Clear removes it.
        s.save_profile(ssh("a", &[]), SecretEdit::Keep, SecretEdit::Keep)
            .unwrap();
        assert!(s.secret("a", Secret::Password).is_some());
        s.save_profile(ssh("a", &[]), SecretEdit::Clear, SecretEdit::Keep)
            .unwrap();
        assert!(s.secret("a", Secret::Password).is_none());
    }

    struct FailingStore;
    impl SecretStore for FailingStore {
        fn get(&self, _: &str) -> Result<Option<String>, SecretError> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
            Err(SecretError("keychain locked".into()))
        }
        fn delete(&self, _: &str) -> Result<(), SecretError> {
            Ok(())
        }
        fn kind(&self) -> StoreKind {
            StoreKind::Keychain
        }
    }

    #[test]
    fn secret_failure_still_saves_profile_and_reports() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = state(dir.path(), Arc::new(FailingStore));
        let err = s
            .save_profile(
                ssh("a", &[]),
                SecretEdit::Set("pw".into()),
                SecretEdit::Keep,
            )
            .unwrap_err();
        assert!(err.contains("keychain locked"), "{err}");
        assert!(s.lib.get("a").is_some());
        let reloaded = state(dir.path(), Arc::new(MemoryStore::default()));
        assert!(reloaded.lib.get("a").is_some(), "profile persisted");
    }

    #[test]
    fn delete_profile_deletes_secrets_but_keeps_jump_references() {
        let dir = tempfile::tempdir().unwrap();
        let mem = Arc::new(MemoryStore::default());
        let mut s = state(dir.path(), mem.clone());
        s.save_profile(
            ssh("bastion", &[]),
            SecretEdit::Set("x".into()),
            SecretEdit::Keep,
        )
        .unwrap();
        s.save_profile(ssh("t", &["bastion"]), SecretEdit::Keep, SecretEdit::Keep)
            .unwrap();
        assert_eq!(s.jump_dependents("bastion"), vec!["n-t".to_string()]);
        s.delete_profile("bastion").unwrap();
        assert!(s.secret("bastion", Secret::Password).is_none());
        // The reference stays: connecting then fails clearly instead of
        // silently going direct (and sending the password elsewhere).
        assert_eq!(
            s.lib.get("t").unwrap().ssh().unwrap().jumps,
            vec!["bastion".to_string()]
        );
    }

    #[test]
    fn duplicate_copies_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = state(dir.path(), Arc::new(MemoryStore::default()));
        s.save_profile(
            ssh("a", &[]),
            SecretEdit::Set("pw".into()),
            SecretEdit::Keep,
        )
        .unwrap();
        let id = s.duplicate("a").unwrap().unwrap();
        assert_eq!(s.secret(&id, Secret::Password).as_deref(), Some("pw"));
        assert_eq!(s.lib.get(&id).unwrap().name, "n-a copy");
    }

    #[test]
    fn resolve_prefers_library_then_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = state(dir.path(), Arc::new(MemoryStore::default()));
        let mut snap = ssh("a", &[]);
        snap.name = "old".into();
        assert_eq!(s.resolve(&snap).name, "old");
        s.save_profile(ssh("a", &[]), SecretEdit::Keep, SecretEdit::Keep)
            .unwrap();
        assert_eq!(s.resolve(&snap).name, "n-a");
    }

    #[test]
    fn unreadable_library_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.json");
        std::fs::write(&path, b"{ not json").unwrap();
        // Corrupt files are moved aside (Recovered) and saving works.
        let (mut s, notice) = LibraryState::load(
            Store::new(dir.path().to_path_buf()),
            Arc::new(MemoryStore::default()),
        );
        assert!(notice.unwrap().contains("moved to"));
        s.save_profile(ssh("a", &[]), SecretEdit::Keep, SecretEdit::Keep)
            .unwrap();
        assert!(!s.first_run);
    }

    #[test]
    fn first_run_imports_netpet_once() {
        let data = tempfile::tempdir().unwrap();
        let electron = tempfile::tempdir().unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../facterm-core/tests/fixtures/netpet-config-1.json");
        std::fs::copy(fixture, electron.path().join("netpet-config.json")).unwrap();

        let mut known = KnownHosts::default();
        let mut s = state(data.path(), Arc::new(MemoryStore::default()));
        assert!(s.first_run);
        let r = s
            .import_netpet(&electron.path().join("netpet-config.json"), &mut known)
            .unwrap();
        assert_eq!(r.added, 5);
        assert!(import_summary(&r).starts_with("Imported 5 sessions"));

        let s2 = state(data.path(), Arc::new(MemoryStore::default()));
        assert!(
            !s2.first_run,
            "sessions.json now exists, so no second import"
        );
        assert_eq!(s2.lib.profiles.len(), 5);
    }

    #[test]
    fn seed_only_on_fresh_install() {
        let data = tempfile::tempdir().unwrap();
        let mut s = state(data.path(), Arc::new(MemoryStore::default()));
        assert!(s.seed_if_fresh());
        assert_eq!(s.lib.profiles.len(), 4);
        assert!(s.lib.profiles.iter().all(|p| p.folder == "Simulated Lab"));
        assert!(s.lib.folders.contains(&"Simulated Lab".to_string()));
        let mut again = state(data.path(), Arc::new(MemoryStore::default()));
        assert!(!again.seed_if_fresh(), "sessions.json exists now");
        assert_eq!(again.lib.profiles.len(), 4);
        // Fresh but something was imported: no samples.
        let other = tempfile::tempdir().unwrap();
        let mut imported = state(other.path(), Arc::new(MemoryStore::default()));
        imported.lib.upsert(ssh("a", &[]));
        assert!(!imported.seed_if_fresh());
    }

    #[test]
    fn import_through_the_framework_saves_and_skips_duplicates() {
        use facterm_core::import::framework::{ImportFile, Selection, SessionImporter};
        use facterm_core::import::mobaxterm::MobaXtermImporter;
        let data = tempfile::tempdir().unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../facterm-core/tests/fixtures/mobaxterm/basic.mxtsessions");
        let file = ImportFile::new(path.to_string_lossy(), std::fs::read(&path).unwrap());
        let imp = MobaXtermImporter;
        let mut s = state(data.path(), Arc::new(MemoryStore::default()));
        let parsed = imp.parse(std::slice::from_ref(&file));
        let mut sel = Selection::defaults(&imp.preview(&parsed, &s.lib));
        sel.root_folder = "Imported/MobaXterm".into();
        let r = s.apply_import(imp.import(&parsed, &sel, &s.lib)).unwrap();
        assert!(r.added.len() >= 8, "{r:?}");
        assert!(
            s.lib
                .folders
                .iter()
                .any(|f| f.starts_with("Imported/MobaXterm/")),
            "{:?}",
            s.lib.folders
        );
        let again = state(data.path(), Arc::new(MemoryStore::default()));
        assert_eq!(again.lib.profiles.len(), s.lib.profiles.len(), "saved");
        let parsed = imp.parse(&[file]);
        let mut sel = Selection::defaults(&imp.preview(&parsed, &again.lib));
        sel.root_folder = "Imported/MobaXterm".into();
        assert!(sel.keys.is_empty(), "everything already exists: {sel:?}");
    }

    #[test]
    fn import_error_is_reported() {
        let data = tempfile::tempdir().unwrap();
        let empty = tempfile::tempdir().unwrap();
        let mut s = state(data.path(), Arc::new(MemoryStore::default()));
        let err = s
            .import_netpet(
                &empty.path().join("netpet-config.json"),
                &mut KnownHosts::default(),
            )
            .unwrap_err();
        assert!(err.contains("netpet-config.json"), "{err}");
    }
}
