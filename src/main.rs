use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

const HELP: &str = "\
Forge — development environment diagnostics (not yet implemented)

Usage: forge [OPTION]

Options:
  -h, --help     Print help
  -V, --version  Print version
";
const VERSION: &str = concat!("forge ", env!("CARGO_PKG_VERSION"), "\n");

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let argument = arguments.next();
    let output = match (argument.as_deref(), arguments.next()) {
        (None, None) => HELP,
        (Some(flag), None) if flag == "-h" || flag == "--help" => HELP,
        (Some(flag), None) if flag == "-V" || flag == "--version" => VERSION,
        _ => {
            let _ = writeln!(io::stderr(), "forge: unsupported arguments; see --help");
            return ExitCode::from(2);
        }
    };

    if io::stdout().write_all(output.as_bytes()).is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
