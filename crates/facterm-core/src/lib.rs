//! facterm-core: data model, layout tree, storage and the transport contract.
//! No UI and no network I/O live here.

pub mod ai;
pub mod backup;
pub mod confbackup;
pub mod files;
pub mod highlight;
pub mod import;
pub mod input;
pub mod known_hosts;
pub mod layout;
pub mod library;
pub mod logging;
pub mod monitor;
pub mod palette;
pub mod parsers;
pub mod profile;
pub mod redact;
pub mod secrets;
pub mod security;
pub mod snippets;
pub mod store;
pub mod textdiff;
pub mod transport;
pub mod tunnel;
pub mod workspace;
