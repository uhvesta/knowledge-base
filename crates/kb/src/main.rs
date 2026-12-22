mod cli;
mod history;
mod hook;
mod lesson;
mod mcp;
mod memory;
mod output;
mod remote;
mod run;
mod serve;
mod setup;
mod skills;
mod ssh;

use std::process::ExitCode;

use clap::Parser;
use clap::error::ErrorKind;

use crate::cli::Cli;

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            let _ = err.print();
            // Usage mistakes are invalid input, so they share its exit code.
            let code = match err.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => 0,
                _ => 4,
            };
            return ExitCode::from(code);
        }
    };
    let json = cli.json;
    match run::run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            output::error(&err, json);
            ExitCode::from(err.exit_code())
        }
    }
}
