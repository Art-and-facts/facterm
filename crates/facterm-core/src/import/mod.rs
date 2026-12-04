//! One-shot importers from other apps' data.

pub mod framework;
pub mod mobaxterm;
pub mod netpet;
pub mod remmina;
pub mod royalts;

pub use framework::{
    Candidate, Confidence, Duplicate, ImportFile, Issue, MergeStrategy, Outcome, Parsed, Preview,
    PreviewRow, Report, SecretState, Selection, SessionImporter, Severity,
};

/// Every session importer, for the import window and format detection.
pub fn all_importers() -> Vec<Box<dyn SessionImporter>> {
    // MobaXterm and OpenSSH are added here too.
    vec![
        Box::new(remmina::RemminaImporter),
        Box::new(royalts::RoyalTsImporter),
    ]
}

/// What an import did, shown to the user afterwards.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    pub skipped_existing: usize,
    pub secrets_stored: usize,
    pub known_hosts: usize,
    /// Human-readable lines for everything that could not be imported as is.
    pub problems: Vec<String>,
    pub ai: Option<AiImport>,
}

/// Non-secret AI settings found in the import (the key goes to the secret store).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiImport {
    pub provider: String,
    pub model: String,
    pub base_url: Option<String>,
}
