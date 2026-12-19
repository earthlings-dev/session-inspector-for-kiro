//! Combine licenses for bundled frontend modules and the Rust application targets.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

use super::Result;

/// Include a tool's diagnostics when the build or inventory fails.
fn output(command: &mut Command) -> Result<String> {
  let result = command.output()?;
  if !result.status.success() {
    return Err(
      format!(
        "{} failed with {}: {}",
        command.get_program().to_string_lossy(),
        result.status,
        String::from_utf8_lossy(&result.stderr)
      )
      .into(),
    );
  }
  Ok(String::from_utf8(result.stdout)?)
}

/// Parse a package manifest from disk.
fn json(file: &Path) -> Result<Value> {
  Ok(serde_json::from_slice(&fs::read(file)?)?)
}

/// Required fields identify packages unambiguously.
fn field<'a>(record: &'a Value, key: &str) -> Result<&'a str> {
  record
    .get(key)
    .and_then(Value::as_str)
    .ok_or_else(|| format!("missing {key}").into())
}

/// Resolve a source to the nearest named, versioned package.
#[allow(
  clippy::single_call_fn,
  reason = "Bundled sources can belong to nested package directories without their own version."
)]
fn package_root(file: &Path) -> Result<PathBuf> {
  for directory in file.ancestors().skip(1) {
    let manifest = directory.join("package.json");
    if manifest.is_file() {
      let package = json(&manifest)?;
      if field(&package, "name").is_ok() && field(&package, "version").is_ok() {
        return Ok(directory.canonicalize()?);
      }
    }
  }
  Err("Bun reported a bundled module without a package manifest".into())
}

/// Match license filename families only on token boundaries.
#[allow(
  clippy::single_call_fn,
  reason = "Filename tokens identify alternate licenses separately from notice files."
)]
fn family(file: &str) -> Option<&'static str> {
  let stem = file
    .strip_prefix("license")
    .or_else(|| file.strip_prefix("licence"))
    .unwrap_or(file);
  ["Apache", "MIT", "BSD", "Zlib", "ISC", "MPL", "Unlicense", "Unicode", "CC0"]
    .into_iter()
    .find(|family| {
      stem
        .split(|ch: char| !(ch.is_ascii_alphabetic() || *family == "CC0" && ch == '0'))
        .any(|word| word.eq_ignore_ascii_case(family))
    })
}

/// Preserve notices and prefer files matching Cargo About's elected license.
fn texts(directory: &Path, elected: Option<&str>) -> Result<Vec<String>> {
  let mut files = Vec::new();
  for entry in fs::read_dir(directory)? {
    let path = entry?.path();
    let Some(name) = path.file_name() else { continue };
    let lower = name.to_string_lossy().to_ascii_lowercase();
    if (["license", "licence", "copying", "notice"]
      .iter()
      .any(|start| lower.starts_with(start))
      || (elected.is_some() && (lower.starts_with("copyright") || lower.starts_with("unlicense"))))
      && path.is_file()
    {
      let notice = lower.starts_with("notice");
      let keep = notice || elected.is_none_or(|chosen| family(&lower).is_none_or(|kind| chosen.contains(kind)));
      files.push((path, keep, notice));
    }
  }
  files.sort();
  let filter = files.iter().any(|entry| entry.1 && !entry.2);
  files
    .into_iter()
    .filter(|entry| !filter || entry.1)
    .map(|entry| Ok(fs::read_to_string(entry.0)?.trim().to_owned()))
    .collect()
}

/// Format a package entry using the appropriate upstream URL preference.
fn label(metadata: &Value, npm: bool) -> Result<String> {
  let mut line = format!("{} {}", field(metadata, "name")?, field(metadata, "version")?);
  if let Ok(license) = field(metadata, "license") {
    write!(line, " ({license})")?;
  }
  let homepage = field(metadata, "homepage").ok();
  let repo = field(metadata, "repository")
    .ok()
    .or_else(|| metadata.pointer("/repository/url").and_then(Value::as_str));
  if npm {
    if let Some(link) = homepage.or(repo) {
      write!(line, "\n   {}", link.trim_start_matches("git+"))?;
    }
    return Ok(line);
  }
  if let Some(link) = repo.or(homepage) {
    write!(line, "\n      {link}")?;
  }
  Ok(line)
}

/// Bun reports the input modules that contribute bytes to the actual production bundle.
#[allow(
  clippy::single_call_fn,
  reason = "Frontend attribution must cover only packages in the production bundle."
)]
fn frontend(root: &Path) -> Result<Vec<String>> {
  let inventory = output(Command::new("bun").current_dir(root).args(["frontend.ts", "inventory"]))?;
  let files: Vec<String> = serde_json::from_str(&inventory)?;
  if files.is_empty() {
    return Err("empty Bun package inventory".into());
  }
  let packages = files
    .iter()
    .map(|file| package_root(&root.join(file)))
    .collect::<Result<BTreeSet<_>>>()?;
  let mut parts = Vec::new();
  for dir in packages {
    let manifest = json(&dir.join("package.json"))?;
    let licenses = texts(&dir, None)?;
    if licenses.is_empty() {
      return Err(format!("missing license for {}", field(&manifest, "name")?).into());
    }
    parts.push(format!("** {}\n\n{}\n", label(&manifest, true)?, licenses.join("\n\n")));
  }
  parts.sort();
  Ok(parts)
}

/// A crate may have several elected licenses in the release target matrix.
#[derive(Default)]
struct Attribution {
  /// Source directory supplied by Cargo About.
  directory: PathBuf,
  /// License identifiers and their canonical texts.
  licenses:  BTreeMap<String, String>,
}

/// License decisions by package name and version.
type Inventory = BTreeMap<(String, String), Attribution>;

/// Read the marker-delimited output from the application's about.hbs.
#[allow(
  clippy::single_call_fn,
  reason = "The Cargo About template defines its own record format."
)]
fn parse_about(raw: &str) -> Result<Inventory> {
  let mut crates = BTreeMap::new();
  for block in raw.split("@@@LICENSE ").skip(1) {
    let (head, body) = block.split_once("@@@TEXT\n").ok_or("missing license body")?;
    let mut lines = head.lines();
    let id = lines.next().ok_or("missing license id")?.trim();
    for line in lines.filter_map(|line| line.strip_prefix("@@@CRATE ")) {
      let mut fields = line.splitn(3, ' ');
      let key = (
        fields.next().ok_or("missing name")?.to_owned(),
        fields.next().ok_or("missing version")?.to_owned(),
      );
      let manifest = Path::new(fields.next().ok_or("missing manifest path")?);
      let entry: &mut Attribution = crates.entry(key).or_default();
      manifest.parent().ok_or("invalid manifest")?.clone_into(&mut entry.directory);
      entry.licenses.extend([(id.to_owned(), body.trim().to_owned())]);
    }
  }
  if crates.is_empty() {
    return Err("empty Cargo About inventory".into());
  }
  Ok(crates)
}

/// Fill SPDX placeholders when the published crate lacks its own license files.
#[allow(
  clippy::single_call_fn,
  reason = "Only packages without license files require the SPDX attribution fallback."
)]
fn fallback(metadata: &Value, body: &str) -> Result<String> {
  let authors = metadata
    .get("authors")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .collect::<Vec<_>>()
    .join(", ");
  let holders = if authors.is_empty() {
    format!("The {} authors", field(metadata, "name")?)
  } else {
    authors
  };
  let copyright = format!("Copyright (c) {holders}");
  if let Some(line) = body.lines().find(|line| {
    matches!(
      line.trim().trim_end_matches('.'),
      "Copyright (c) <year> <copyright holders>" | "Copyright (c) <year> <owner>"
    )
  }) && let Some((before, after)) = body.split_once(line)
  {
    return Ok(
      format!("{}\n{copyright}\n{}", before.trim_end(), after.trim_start())
        .trim()
        .to_owned(),
    );
  }
  Ok(format!("{copyright}\n\n{body}"))
}

/// Sort underscores ahead of hyphens in package names.
fn sort_key(name: &str) -> String {
  name.to_ascii_lowercase().replace('_', "!")
}

/// Group packages with identical license text, keeping each package's own notice.
#[allow(
  clippy::single_call_fn,
  reason = "The Rust inventory joins Cargo About's license decisions to Cargo package metadata."
)]
fn rust(root: &Path) -> Result<(usize, String)> {
  let app = root.join("src-tauri");
  let raw = output(
    Command::new("cargo")
      .current_dir(&app)
      .args(["about", "generate", "-c", "about.toml", "about.hbs"]),
  )?;
  let report = output(
    Command::new("cargo")
      .current_dir(&app)
      .args(["metadata", "--format-version", "1"]),
  )?;
  let metadata: Value = serde_json::from_str(&report)?;
  let mut by_id = BTreeMap::new();
  for package in metadata
    .get("packages")
    .and_then(Value::as_array)
    .ok_or("missing Cargo packages")?
  {
    by_id.extend([((field(package, "name")?.to_owned(), field(package, "version")?.to_owned()), package)]);
  }
  let mut groups = BTreeMap::<String, Vec<String>>::new();
  let mut count = 0_usize;
  let canonical_root = root.canonicalize()?;
  for (key, attribution) in parse_about(&raw.replace("\r\n", "\n"))? {
    if attribution.directory.canonicalize()?.starts_with(&canonical_root) {
      continue;
    }
    let package = by_id.get(&key).ok_or_else(|| format!("missing metadata for {}", key.0))?;
    let chosen = attribution.licenses.keys().cloned().collect::<Vec<_>>().join(" ");
    let mut licenses = texts(&attribution.directory, Some(&chosen))?;
    if licenses.is_empty() {
      for body in attribution.licenses.values() {
        licenses.push(fallback(package, body)?);
      }
    }
    let joined = licenses.join(&format!("\n\n{}\n\n", ". ".repeat(20).trim()));
    groups.entry(joined).or_default().push(label(package, false)?);
    count = count.saturating_add(1);
  }
  let divider = "=".repeat(80);
  let mut sections = Vec::new();
  for (body, mut packages) in groups {
    packages.sort_by_cached_key(|line| sort_key(line));
    sections.push(format!("{divider}\n  - {}\n{divider}\n\n{body}\n", packages.join("\n  - ")));
  }
  sections.sort_by_cached_key(|section| sort_key(section.lines().nth(1).unwrap_or_default()));
  Ok((count, sections.join("\n")))
}

/// Write the attribution file only after both inventories are complete.
#[allow(
  clippy::single_call_fn,
  reason = "The license command assembles the complete distribution notice before writing it."
)]
pub(super) fn generate(root: &Path) -> Result<()> {
  writeln!(io::stderr(), "Collecting bundled frontend licenses")?;
  let packages = frontend(root)?;
  writeln!(io::stderr(), "Collecting Rust licenses for desktop targets")?;
  let (count, crates) = rust(root)?;
  let rule = "-".repeat(80);
  let contents = format!(
    include_str!("notice.txt"),
    rule = rule,
    packages = packages.len(),
    count = count,
    template = include_str!("create-vite.txt"),
    frontend = packages.join("\n"),
    crates = crates,
  );
  let mut notice = String::new();
  for line in contents.lines() {
    writeln!(notice, "{}", line.trim_end_matches([' ', '\t']))?;
  }
  notice.push('\n');
  fs::write(root.join("THIRD-PARTY-LICENSES"), notice)?;
  Ok(writeln!(
    io::stderr(),
    "Wrote THIRD-PARTY-LICENSES with {} frontend packages and {count} Rust crates",
    packages.len()
  )?)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn separates_elected_text_from_other_licenses_and_keeps_notices() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for name in ["LICENSE-APACHE", "LICENSE-MIT", "NOTICE"] {
      fs::write(dir.path().join(name), name)?;
    }
    if texts(dir.path(), Some("MIT"))? != ["LICENSE-MIT", "NOTICE"] || texts(dir.path(), None)?.len() != 3 {
      return Err("incorrect license selection".into());
    }
    Ok(())
  }

  #[test]
  fn reads_manifest_paths_with_spaces_and_requires_license_bodies() -> Result<()> {
    let entries = parse_about("@@@LICENSE MIT\n@@@CRATE example 1.0.0 package dir/Cargo.toml\n@@@TEXT\ntext\n")?;
    let package = entries.get(&("example".into(), "1.0.0".into())).ok_or("missing crate")?;
    if package.directory != Path::new("package dir") || parse_about("@@@LICENSE MIT\n").is_ok() {
      return Err("invalid attribution record".into());
    }
    Ok(())
  }
}
