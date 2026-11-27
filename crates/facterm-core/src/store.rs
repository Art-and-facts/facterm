//! Atomic, versioned JSON files in the app's data folder.

use anyhow::Context;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::Write;
use std::path::{Path, PathBuf};

/// A persisted document that carries its format version.
pub trait Versioned {
    const VERSION: u32;
    fn version(&self) -> u32;
}

#[derive(Debug)]
pub enum LoadOutcome<T> {
    Loaded(T),
    /// No file yet; the default value.
    Missing(T),
    /// The file was corrupt or from a newer version. It was moved to
    /// `moved_to` and the default value is returned.
    Recovered {
        value: T,
        moved_to: PathBuf,
    },
    /// The file exists but could not be read, or was bad and could not be
    /// moved aside. It is left untouched; the caller must not save over it.
    Failed {
        value: T,
        error: String,
    },
}

impl<T> LoadOutcome<T> {
    pub fn into_value(self) -> T {
        match self {
            LoadOutcome::Loaded(v) | LoadOutcome::Missing(v) => v,
            LoadOutcome::Recovered { value, .. } | LoadOutcome::Failed { value, .. } => value,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Store {
        Store { dir }
    }

    /// The platform config folder for facterm.
    pub fn default_dir() -> PathBuf {
        directories::ProjectDirs::from("", "", "facterm")
            .map(|d| d.config_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".facterm"))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.json"))
    }

    pub fn load<T: DeserializeOwned + Default + Versioned>(&self, name: &str) -> LoadOutcome<T> {
        let path = self.path(name);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return LoadOutcome::Missing(T::default());
            }
            Err(e) => {
                return LoadOutcome::Failed {
                    value: T::default(),
                    error: format!("could not read {}: {e}", path.display()),
                };
            }
        };
        match serde_json::from_slice::<T>(&bytes) {
            Ok(v) if v.version() <= T::VERSION => LoadOutcome::Loaded(v),
            _ => self.recover(&path),
        }
    }

    fn recover<T: Default>(&self, path: &Path) -> LoadOutcome<T> {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let file = path
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut moved_to = path.with_file_name(format!("{file}.bad-{ts}"));
        let mut n = 1;
        while moved_to.exists() {
            moved_to = path.with_file_name(format!("{file}.bad-{ts}-{n}"));
            n += 1;
        }
        match std::fs::rename(path, &moved_to) {
            Ok(()) => LoadOutcome::Recovered {
                value: T::default(),
                moved_to,
            },
            Err(e) => LoadOutcome::Failed {
                value: T::default(),
                error: format!(
                    "{} is unreadable and could not be moved aside: {e}",
                    path.display()
                ),
            },
        }
    }

    /// Write `<name>.json` atomically: temp file in the same folder, fsync, rename.
    pub fn save<T: Serialize>(&self, name: &str, value: &T) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)
            .with_context(|| format!("creating {}", self.dir.display()))?;
        let path = self.path(name);
        let tmp = self.dir.join(format!("{name}.json.tmp"));
        let json = serde_json::to_vec_pretty(value)?;
        {
            let mut f = std::fs::File::create(&tmp)
                .with_context(|| format!("creating {}", tmp.display()))?;
            f.write_all(&json)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }
}
