//! Command line arguments.

use clap::{Parser, Subcommand};

/// FlatCraft drives cutting plotters. Without a command it opens the window.
#[derive(Debug, Parser)]
#[command(name = "flatcraft", version, about)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
pub enum Command {
    /// Serve the MCP tools on stdin and stdout for an AI agent.
    Mcp {
        /// Also open the FlatCraft window, so you can watch the agent work
        /// and confirm USB cuts.
        #[arg(long)]
        window: bool,
    },
}

impl Cli {
    /// Whether a startup error or a crash is shown in a message box on
    /// Windows (`crate::startup_error`). Not for a headless `flatcraft mcp`:
    /// it has no window, an agent reads its stderr, and a box nobody sees
    /// would only keep the process from ending.
    pub fn shows_error_dialogs(&self) -> bool {
        !matches!(self.command, Some(Command::Mcp { window: false }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Option<Command> {
        Cli::try_parse_from(args).unwrap().command
    }

    #[test]
    fn commands() {
        assert_eq!(parse(&["flatcraft"]), None);
        assert_eq!(
            parse(&["flatcraft", "mcp"]),
            Some(Command::Mcp { window: false })
        );
        assert_eq!(
            parse(&["flatcraft", "mcp", "--window"]),
            Some(Command::Mcp { window: true })
        );
        let e = Cli::try_parse_from(["flatcraft", "--version"]).unwrap_err();
        assert_eq!(e.kind(), clap::error::ErrorKind::DisplayVersion);
    }

    #[test]
    fn error_dialogs_are_for_the_window_modes() {
        let shows = |args: &[&str]| Cli::try_parse_from(args).unwrap().shows_error_dialogs();
        assert!(shows(&["flatcraft"]));
        assert!(shows(&["flatcraft", "mcp", "--window"]));
        assert!(!shows(&["flatcraft", "mcp"]));
    }
}
