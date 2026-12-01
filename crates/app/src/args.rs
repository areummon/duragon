//! The command line: `--notes-mcp <db> <exclude> [--web] [--no-notes]` (answered for the AI helpers) and `--data-dir`.
use std::path::PathBuf;

use duragon_core::ai::notes_mcp::{self, McpCliArgs};

#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub data_dir: Option<PathBuf>,
    pub notes_mcp: Option<McpCliArgs>,
}

impl Args {
    pub fn parse_env() -> Self {
        Self::parse(&std::env::args().collect::<Vec<_>>())
    }

    pub fn parse(args: &[String]) -> Self {
        let data_dir = args.iter().position(|a| a == "--data-dir").and_then(|i| args.get(i + 1)).map(PathBuf::from);
        Self { data_dir, notes_mcp: notes_mcp::parse_cli_args(args) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn data_dir_and_notes_mcp() {
        assert_eq!(Args::parse(&args(&["duragon-gpui"])), Args::default());
        assert_eq!(Args::parse(&args(&["duragon-gpui", "--data-dir", "/x"])).data_dir, Some("/x".into()));
        let mcp = Args::parse(&args(&["duragon-gpui", "--notes-mcp", "/d.db", "id", "--web"])).notes_mcp.unwrap();
        assert_eq!((mcp.db.as_str(), mcp.exclude.as_str(), mcp.web, mcp.notes), ("/d.db", "id", true, true));
    }
}
