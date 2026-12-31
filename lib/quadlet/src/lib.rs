//! Shared quadlet stack logic: reading a stack directory, unit file
//! parsing and the rules for interpolating variables and secrets into
//! stack files.
//! Used by Core (to know which secrets a stack needs, and to list its
//! units) and by the agent (to prepare the files it installs).

use std::collections::{BTreeMap, BTreeSet};

use komodo_client::entities::{FileContents, stack::QuadletUnit};
use sha2::{Digest, Sha256};

pub mod idmap;
pub mod ignore;
pub mod install;
pub mod ports;
pub mod prepare;
pub mod read;
pub mod unit;

pub use read::{
  Blob, StackDir, read_installed_dir, read_signed_dir,
  read_stack_dir, resolve_run_directory, sha256_file,
};
pub use unit::ParsedUnit;

/// Podman secret names allow `[a-zA-Z0-9_.-]`.
pub fn secret_safe(input: &str) -> String {
  input
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-'
      {
        c
      } else {
        '_'
      }
    })
    .collect()
}

/// The podman secret name prefix for a stack.
pub fn secret_prefix(stack: &str) -> String {
  secret_safe(stack.trim())
}

pub fn sha256_hex(input: &str) -> String {
  hex::encode(Sha256::digest(input.as_bytes()))
}

/// Hash over the raw stack files, the blob hashes and the hashes of the
/// resolved secret values. Core stores this as `deployed_contents_hash`;
/// the agent computes the same. A stack without blobs or executable files
/// hashes exactly as it did before each was counted.
pub fn contents_hash(
  files: &[FileContents],
  blobs: &[Blob],
  executable: &BTreeSet<String>,
  secret_hashes: &BTreeMap<String, String>,
) -> String {
  let mut files = files.iter().collect::<Vec<_>>();
  files.sort_by(|a, b| a.path.cmp(&b.path));
  let mut hasher = Sha256::new();
  for file in files {
    hasher.update(file.path.as_bytes());
    hasher.update([0]);
    hasher.update(file.contents.as_bytes());
    hasher.update([0]);
  }
  let mut blobs = blobs.iter().collect::<Vec<_>>();
  blobs.sort_by(|a, b| a.path.cmp(&b.path));
  for blob in blobs {
    hasher.update(b"blob:");
    hasher.update(blob.path.as_bytes());
    hasher.update([0]);
    hasher.update(blob.sha256.as_bytes());
    hasher.update([0]);
  }
  for path in executable {
    hasher.update(b"executable:");
    hasher.update(path.as_bytes());
    hasher.update([0]);
  }
  for (name, hash) in secret_hashes {
    hasher.update(name.as_bytes());
    hasher.update([0]);
    hasher.update(hash.as_bytes());
    hasher.update([0]);
  }
  hex::encode(hasher.finalize())
}

/// Parse the quadlet units out of a file list, sorted by file name.
pub fn parse_units(files: &[FileContents]) -> Vec<ParsedUnit> {
  let mut units = files
    .iter()
    .filter_map(|f| unit::parse_unit(&f.path, &f.contents))
    .collect::<Vec<_>>();
  units.sort_by(|a, b| a.unit.file.cmp(&b.unit.file));
  units
}

pub fn units_only(units: &[ParsedUnit]) -> Vec<QuadletUnit> {
  units.iter().map(|u| u.unit.clone()).collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_executable_files_change_the_hash() {
    let files = [FileContents {
      path: "run.sh".into(),
      contents: "#!/bin/sh\n".into(),
    }];
    let blobs = [Blob {
      path: "logo.png".into(),
      sha256: "ab".into(),
    }];
    let secrets = BTreeMap::from([("s_PW".into(), "h1".into())]);
    let hash = |executable: &[&str]| {
      let executable =
        executable.iter().map(|p| p.to_string()).collect();
      contents_hash(&files, &blobs, &executable, &secrets)
    };
    // What 0.8.10 made of the same files. Changing it redeploys every
    // Stack once.
    assert_eq!(
      hash(&[]),
      sha256_hex(
        "run.sh\0#!/bin/sh\n\0blob:logo.png\0ab\0s_PW\0h1\0"
      )
    );
    assert_ne!(hash(&["run.sh"]), hash(&[]));
    assert_ne!(hash(&["logo.png"]), hash(&[]));
    assert_ne!(hash(&["logo.png"]), hash(&["run.sh"]));
  }
}
