//! Assemble the desktop license notice or publish stable download filenames.

pub mod aliases;
pub mod licenses;

use std::env;
use std::error::Error;
use std::io;
use std::io::Write as _;
use std::path::Path;
use std::result;

/// Retain filesystem, subprocess, and format errors at the CLI boundary.
type Result<T> = result::Result<T, Box<dyn Error>>;

/// Resolve the repository independently of the caller's working directory.
fn main() -> Result<()> {
  let root = Path::new(env!("CARGO_MANIFEST_DIR"))
    .parent()
    .ok_or("missing repository root")?;
  let mut args = env::args().skip(1).peekable();
  let command = args.next();
  match (command.as_deref(), args.peek().map(String::as_str)) {
    (Some("--help" | "-h"), _) | (_, Some("--help" | "-h")) => Ok(writeln!(
      io::stdout(),
      "cargo run -p scripts -- <third-party-licenses | publish-download-aliases [--repo OWNER/REPO] [--tag app-vVERSION]>"
    )?),
    (Some("publish-download-aliases"), _) => aliases::publish(root, args),
    (Some("third-party-licenses"), None) => licenses::generate(root),
    _ => Err("expected third-party-licenses or publish-download-aliases, see --help".into()),
  }
}
