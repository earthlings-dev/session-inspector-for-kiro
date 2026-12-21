//! Validate session ids, decode workspace paths, and derive execution file names.

use std::iter::repeat_n;
use std::path::Component;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::Digest as _;
use sha2::Sha256;

/// Accept one normal path component so an id from IPC cannot escape the session directory.
pub(in crate::backend) fn is_safe_path_component(id: &str) -> bool {
  if id.is_empty() || id.contains('\0') {
    return false;
  }
  let mut comps = Path::new(id).components();
  matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None))
}

/// Ignore characters outside the base64 alphabet, as Node does for workspace ids.
pub(super) fn try_decode(encoded: &str) -> Option<String> {
  let mut padded: String = encoded
    .chars()
    .map(|symbol| match symbol {
      '-' => '+',
      '_' => '/',
      other => other,
    })
    .filter(|&symbol| symbol.is_ascii_alphanumeric() || matches!(symbol, '+' | '/' | '='))
    .collect();
  let width = padded.len().checked_next_multiple_of(4)?;
  padded.extend(repeat_n('=', width.checked_sub(padded.len())?));
  let decoded_bytes = STANDARD.decode(padded.as_bytes()).ok()?;
  let decoded = String::from_utf8_lossy(&decoded_bytes);
  Some(decoded.chars().take_while(|&ch| matches!(ch, ' '..='~') && ch != '?').collect())
}

/// Use the first `len` hex digits of a SHA-256 hash for an IDE directory or execution file.
pub(in crate::backend) fn sha256_hex_prefix(input: &str, len: usize) -> String {
  Sha256::digest(input)
    .iter()
    .flat_map(|&byte| [byte >> 4, byte & 0x0f])
    .take(len)
    .filter_map(|digit| char::from_digit(u32::from(digit), 16))
    .collect()
}

#[cfg(test)]
mod tests {
  use super::is_safe_path_component;
  use super::sha256_hex_prefix;
  use super::try_decode;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;

  #[test]
  fn decoding_handles_unpadded_ids_and_stops_at_workspace_suffixes() -> TestResult {
    for (encoded, path) in [
      ("L3Byb2o", "/proj"),
      ("L3By!b2o=", "/proj"),
      ("L3Byb2o/c3VmZml4", "/proj"),
      ("L3Byb2oAc3VmZml4", "/proj"),
      ("L3Byb2o_c3VmZml4", "/proj"),
    ] {
      equal((encoded, try_decode(encoded).as_deref()), (encoded, Some(path)))?;
    }
    equal(try_decode("A"), None)
  }

  #[test]
  fn sha256_prefix_matches_ide_execution_names() -> TestResult {
    let digest = "ac0f09c0f8bf5e7a4b063d863255f16d8ce9abe600e288d934cf313bcbff63eb";
    equal(sha256_hex_prefix("e2", 32), "ac0f09c0f8bf5e7a4b063d863255f16d")?;
    equal(sha256_hex_prefix("e2", 5), "ac0f0")?;
    equal(sha256_hex_prefix("e2", usize::MAX), digest)
  }

  #[test]
  fn accepts_legitimate_ids() -> TestResult {
    for id in [
      "a1b2c3d4-5e6f-7890-abcd-ef0123456789",
      "sess_01HXYZ",
      "L1VzZXJzL2FuZ21hcy9Qcm9qZWN0cw",
      "plain",
      "foo..bar",
    ] {
      equal((id, is_safe_path_component(id)), (id, true))?;
    }
    Ok(())
  }

  #[test]
  fn rejects_traversal_and_separators() -> TestResult {
    for id in [
      "", ".", "..", "../etc/hosts", "../../../../etc/hosts", "foo/bar", "/etc/passwd", "a/../b", "with\0nul",
    ] {
      equal((id, is_safe_path_component(id)), (id, false))?;
    }
    Ok(())
  }

  #[cfg(windows)]
  #[test]
  fn rejects_windows_separators_and_prefixes() -> TestResult {
    for id in ["..\\..\\secret", "C:\\Windows", "C:foo"] {
      equal((id, is_safe_path_component(id)), (id, false))?;
    }
    Ok(())
  }
}
