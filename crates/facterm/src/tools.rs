//! Which tool windows the rail shows (only those that are implemented).

use crate::shortcuts::Tool;

pub const RAIL: &[Tool] = &[
    Tool::Tunnels,
    Tool::NetTools,
    Tool::Monitoring,
    Tool::Automation,
    Tool::Backups,
    Tool::Import,
    Tool::Security,
];
