//! Validate every platform before uploading any stable installer names.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use serde_json::Value;

use super::Result;

/// Only these six release assets may be replaced.
const INSTALLERS: [(&str, &str); 6] = [
  (
    "Kiro.Sessions.Inspector_*_aarch64.dmg",
    "Kiro-Sessions-Inspector-macOS-Apple-Silicon.dmg",
  ),
  ("Kiro.Sessions.Inspector_*_x64.dmg", "Kiro-Sessions-Inspector-macOS-Intel.dmg"),
  ("Kiro.Sessions.Inspector_*_x64-setup.exe", "Kiro-Sessions-Inspector-Windows-x64.exe"),
  (
    "Kiro.Sessions.Inspector_*_amd64.AppImage",
    "Kiro-Sessions-Inspector-Linux-x64.AppImage",
  ),
  ("Kiro.Sessions.Inspector_*_amd64.deb", "Kiro-Sessions-Inspector-Linux-x64.deb"),
  ("Kiro.Sessions.Inspector-*-1.x86_64.rpm", "Kiro-Sessions-Inspector-Linux-x64.rpm"),
];

/// Match filenames at the download root, including invalid matches in the count.
#[allow(
  clippy::single_call_fn,
  reason = "All six originals must pass validation before staging any aliases."
)]
fn collect(directory: &Path) -> Result<Vec<(PathBuf, &'static str)>> {
  let entries = fs::read_dir(directory)?.collect::<io::Result<Vec<_>>>()?;
  let mut selected = Vec::new();
  for (pattern, alias) in INSTALLERS {
    let (prefix, suffix) = pattern.split_once('*').ok_or("invalid installer pattern")?;
    let matches: Vec<_> = entries
      .iter()
      .filter(|entry| {
        entry
          .file_name()
          .to_str()
          .and_then(|name| name.strip_prefix(prefix))
          .is_some_and(|rest| rest.ends_with(suffix))
      })
      .collect();
    let [entry] = *matches.as_slice() else {
      return Err(format!("Expected one asset matching '{pattern}', found {}", matches.len()).into());
    };
    let metadata = fs::symlink_metadata(entry.path())?;
    if !metadata.is_file() || metadata.len() == 0 {
      return Err(format!("Expected nonempty regular file {}", entry.file_name().to_string_lossy()).into());
    }
    selected.push((entry.path(), alias));
  }
  Ok(selected)
}

/// Enforce the release transfer deadline and reap the child before cleaning its files.
fn transfer(command: &mut Command) -> Result<()> {
  let mut child = command.spawn()?;
  let start = Instant::now();
  loop {
    match child.try_wait() {
      Ok(Some(status)) if status.success() => return Ok(()),
      Ok(Some(status)) => return Err(format!("gh exited with {status}").into()),
      Ok(None) if start.elapsed() < Duration::from_secs(600) => thread::sleep(Duration::from_millis(100)),
      outcome => {
        let cause = outcome
          .err()
          .map_or_else(|| "gh timed out after 600 seconds".into(), |error| error.to_string());
        let stopped = child.kill();
        let status = child.wait().map_err(|error| format!("{cause}, wait failed: {error}"))?;
        stopped.map_err(|error| format!("{cause}, kill failed: {error}, final status {status}"))?;
        return Err(cause.into());
      }
    }
  }
}

/// Resolve the destination before contacting GitHub.
#[allow(
  clippy::single_call_fn,
  reason = "Argument and configuration validation must precede all GitHub operations."
)]
fn destination(root: &Path, mut args: impl Iterator<Item = String>, default_repo: Option<String>) -> Result<(String, String)> {
  let mut repository = default_repo;
  let mut version_tag = None;
  while let Some(arg) = args.next() {
    let (key, inline) = arg
      .split_once('=')
      .map_or((arg.as_str(), None), |(key, raw)| (key, Some(raw.to_owned())));
    let target = match key {
      "--repo" => &mut repository,
      "--tag" => &mut version_tag,
      _ => return Err(format!("unknown argument {arg}").into()),
    };
    *target = Some(
      inline
        .or_else(|| args.next())
        .ok_or_else(|| format!("missing argument for {key}"))?,
    );
  }
  let repo = repository
    .filter(|name| {
      let mut parts = name.split('/');
      !name.starts_with('-')
        && parts.next().is_some_and(|part| !part.is_empty())
        && parts.next().is_some_and(|part| !part.is_empty())
        && parts.next().is_none()
    })
    .ok_or("--repo must be an owner/repository name")?;
  let tag = if let Some(requested) = version_tag {
    requested
  } else {
    let config: Value = serde_json::from_slice(&fs::read(root.join("src-tauri/tauri.conf.json"))?)?;
    format!(
      "app-v{}",
      config.get("version").and_then(Value::as_str).ok_or("missing app version")?
    )
  };
  if !tag.starts_with("app-v") {
    return Err("--tag must start with app-v".into());
  }
  Ok((repo, tag))
}

/// Stage verified copies in a private directory. Never upload the originals or signatures.
#[allow(
  clippy::single_call_fn,
  reason = "The release command owns the download, validation, and upload sequence."
)]
pub(super) fn publish(root: &Path, args: impl Iterator<Item = String>) -> Result<()> {
  let (repo, tag) = destination(root, args, env::var("GITHUB_REPOSITORY").ok())?;
  let directory = tempfile::Builder::new().prefix("kiro-download-aliases-").tempdir()?;
  writeln!(io::stderr(), "Downloading installers for {repo} {tag}")?;
  transfer(
    Command::new("gh")
      .args(["release", "download", &tag, "--repo", &repo, "--dir"])
      .arg(directory.path())
      .args(INSTALLERS.into_iter().flat_map(|(pattern, _)| ["--pattern", pattern])),
  )?;
  let originals = collect(directory.path())?;
  let output = directory.path().join("aliases");
  fs::create_dir_all(&output)?;
  let mut copies = Vec::new();
  for (source, alias) in originals {
    let copy = output.join(alias);
    let bytes = fs::copy(&source, &copy)?;
    if bytes == 0 {
      return Err(format!("empty copy for {alias}").into());
    }
    writeln!(
      io::stdout(),
      "{} -> {alias}",
      source.file_name().and_then(OsStr::to_str).ok_or("invalid filename")?
    )?;
    copies.push(copy);
  }
  writeln!(io::stderr(), "Uploading six aliases for {repo} {tag}")?;
  transfer(
    Command::new("gh")
      .args(["release", "upload", &tag, "--repo", &repo, "--clobber"])
      .args(copies),
  )?;
  Ok(directory.close()?)
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Expected platform pairs are independent of the download patterns.
  const CASES: [(&str, &str); 6] = [
    ("Kiro.Sessions.Inspector_9.8.7_aarch64.dmg", "macOS-Apple-Silicon.dmg"),
    ("Kiro.Sessions.Inspector_9.8.7_x64.dmg", "macOS-Intel.dmg"),
    ("Kiro.Sessions.Inspector_9.8.7_x64-setup.exe", "Windows-x64.exe"),
    ("Kiro.Sessions.Inspector_9.8.7_amd64.AppImage", "Linux-x64.AppImage"),
    ("Kiro.Sessions.Inspector_9.8.7_amd64.deb", "Linux-x64.deb"),
    ("Kiro.Sessions.Inspector-9.8.7-1.x86_64.rpm", "Linux-x64.rpm"),
  ];

  /// An offline download directory with distinct bytes for each installer.
  fn fixture() -> Result<tempfile::TempDir> {
    let directory = tempfile::tempdir()?;
    for (name, platform) in CASES {
      fs::write(directory.path().join(name), platform)?;
    }
    Ok(directory)
  }

  #[test]
  fn maps_every_platform_and_ignores_existing_aliases_and_signatures() -> Result<()> {
    let directory = fixture()?;
    for (_, platform) in CASES {
      fs::write(directory.path().join(format!("Kiro-Sessions-Inspector-{platform}")), "old alias")?;
    }
    fs::write(
      directory.path().join("Kiro.Sessions.Inspector_9.8.7_amd64.AppImage.sig"),
      "signature",
    )?;
    let result = collect(directory.path())?;
    if result.len() != CASES.len() {
      return Err("wrong alias count".into());
    }
    for (name, platform) in CASES {
      let source = directory.path().join(name);
      let alias = format!("Kiro-Sessions-Inspector-{platform}");
      if !result.iter().any(|pair| pair.0 == source && pair.1 == alias) || fs::read_to_string(source)? != platform {
        return Err(format!("incorrect or modified {platform}").into());
      }
    }
    Ok(())
  }

  #[test]
  fn missing_empty_or_ambiguous_installer_rejects_the_entire_release() -> Result<()> {
    let directory = fixture()?;
    let installer = directory.path().join("Kiro.Sessions.Inspector_9.8.7_amd64.deb");
    fs::remove_file(&installer)?;
    if collect(directory.path()).is_ok() {
      return Err("accepted missing platform".into());
    }
    fs::write(&installer, [])?;
    if collect(directory.path()).is_ok() {
      return Err("accepted empty file".into());
    }
    fs::write(installer, "installer")?;
    fs::write(directory.path().join("Kiro.Sessions.Inspector_9.8.8_aarch64.dmg"), "duplicate")?;
    if collect(directory.path()).is_ok() {
      return Err("accepted duplicate".into());
    }
    Ok(())
  }

  #[cfg(unix)]
  #[test]
  fn rejects_symlink_even_with_nonempty_target() -> Result<()> {
    use std::os::unix::fs::symlink;
    let directory = fixture()?;
    let file = directory.path().join("Kiro.Sessions.Inspector_9.8.7_amd64.deb");
    let target = directory.path().join("target");
    fs::rename(&file, &target)?;
    symlink(target, file)?;
    if collect(directory.path()).is_ok() {
      return Err("accepted symlink".into());
    }
    Ok(())
  }

  #[test]
  fn validates_release_destination_before_download() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let config = directory.path().join("src-tauri");
    fs::create_dir_all(&config)?;
    fs::write(config.join("tauri.conf.json"), r#"{"version":"1.2.3"}"#)?;
    let run = |args: Vec<&str>| destination(directory.path(), args.into_iter().map(str::to_owned), Some("org/project".into()));
    if run(Vec::new())? != ("org/project".to_owned(), "app-v1.2.3".to_owned())
      || run(vec!["--repo", "other/project", "--tag=app-v9"])? != ("other/project".to_owned(), "app-v9".to_owned())
    {
      return Err("incorrect release destination".into());
    }
    for args in [vec!["--tag", "bad"], vec!["--repo", "-a/b"], vec!["--repo", "org/"], vec![
      "--repo",
    ]] {
      if run(args).is_ok() {
        return Err("accepted invalid arguments".into());
      }
    }
    Ok(())
  }
}
