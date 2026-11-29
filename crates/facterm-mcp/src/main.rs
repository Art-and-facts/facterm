//! `facterm-mcp`: the stdio MCP server agents launch. It forwards to the
//! running facterm app. A console program, so stdio works on Windows too
//! (the GUI `facterm.exe` cannot serve stdio there; elsewhere `facterm mcp`
//! does the same thing).

fn main() {
    let dir = std::env::var_os("FACTERM_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(facterm_core::store::Store::default_dir);
    let ep = facterm_mcp::shim::Endpoint::load(&dir);
    let code = facterm_mcp::shim::run(std::io::stdin().lock(), std::io::stdout(), ep);
    std::process::exit(code);
}
