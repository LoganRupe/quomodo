//! Reading a stack directory. Core reads its own clone to list units and
//! resolve secrets; the agent reads the run directory to deploy it. Both
//! must classify files the same way, or their contents hashes disagree.

use std::{
  fs::File,
  io::{self, Read as _},
  path::{Component, Path, PathBuf},
};

use anyhow::{Context, anyhow};
use komodo_client::entities::FileContents;
use sha2::{Digest, Sha256};

/// Text files up to this size are read, interpolated and shown in the UI.
/// Anything larger, or not UTF-8, is a blob.
pub const MAX_TEXT_BYTES: u64 = 1024 * 1024;

/// All of a stack's text together, with `ENTRY_BYTES` and the path of
/// every file and directory. Core stores the latest and the deployed
/// files in one document, and mongo refuses one over 16 MiB.
pub const MAX_STACK_BYTES: usize = 7 * 1024 * 1024;

/// What a file or directory costs beside its path and contents.
const ENTRY_BYTES: usize = 64;

/// A file copied into the quadlet directory byte for byte: binary, or text
/// over `MAX_TEXT_BYTES`. Never interpolated, never shown in the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blob {
  /// Relative to the run directory, with `/` separators.
  pub path: String,
  pub sha256: String,
}

#[derive(Debug, Default)]
pub struct StackDir {
  /// UTF-8 files up to `MAX_TEXT_BYTES`, sorted by path.
  pub files: Vec<FileContents>,
  /// Every other regular file, sorted by path.
  pub blobs: Vec<Blob>,
  /// Files and directories which could not be read, with the error
  /// as contents.
  pub errors: Vec<FileContents>,
}

/// The directory a stack's `run_directory` names inside its clone at
/// `repo_root`. A leading `/` means the repo root. `..`, `.git` (its
/// config can hold the git token) and a symlink out of the repo are
/// refused. A directory that doesn't exist is left to `read_stack_dir`
/// to report.
pub fn resolve_run_directory(
  repo_root: &Path,
  run_directory: &str,
) -> anyhow::Result<PathBuf> {
  let mut path = repo_root.to_path_buf();
  for component in Path::new(run_directory).components() {
    match component {
      Component::Normal(part) => path.push(part),
      Component::RootDir | Component::CurDir => {}
      Component::ParentDir | Component::Prefix(_) => {
        return Err(anyhow!(
          "Run directory {run_directory:?} must stay inside the repo"
        ));
      }
    }
  }
  if let (Ok(root), Ok(resolved)) =
    (repo_root.canonicalize(), path.canonicalize())
  {
    let inside = resolved.strip_prefix(&root).map_err(|_| {
      anyhow!(
        "Run directory {run_directory:?} points outside the repo"
      )
    })?;
    if inside.components().any(|c| c.as_os_str() == ".git") {
      return Err(anyhow!(
        "Run directory {run_directory:?} is inside .git"
      ));
    }
  }
  Ok(path)
}

/// Read every regular file under the run directory, recursively,
/// skipping `.git`. Fails past `MAX_STACK_BYTES`. Blocking; the agent
/// calls it via `spawn_blocking`.
pub fn read_stack_dir(
  run_directory: &Path,
) -> anyhow::Result<StackDir> {
  read_dir(run_directory, MAX_STACK_BYTES)
}

/// `read_stack_dir` for a stack already installed on the host, with no
/// limit: one from before the limit can still be stopped and destroyed.
pub fn read_installed_dir(dir: &Path) -> anyhow::Result<StackDir> {
  read_dir(dir, usize::MAX)
}

fn read_dir(
  run_directory: &Path,
  max_bytes: usize,
) -> anyhow::Result<StackDir> {
  let run_directory =
    run_directory.canonicalize().with_context(|| {
      format!(
        "Stack run directory does not exist: {}",
        run_directory.display()
      )
    })?;
  let mut out = StackDir::default();
  let mut bytes = 0;
  let mut count = |n: usize| {
    bytes += n;
    if bytes > max_bytes {
      return Err(anyhow!(
        "The run directory holds more than {} MiB of text and file names. Point it at the directory holding the stack's unit files.",
        max_bytes / 1024 / 1024
      ));
    }
    Ok(())
  };
  let mut dirs = vec![run_directory.clone()];
  while let Some(dir) = dirs.pop() {
    let entries = match std::fs::read_dir(&dir) {
      Ok(entries) => entries,
      Err(e) => {
        out.errors.push(FileContents {
          path: rel(&run_directory, &dir),
          contents: format!("Failed to read directory: {e}"),
        });
        continue;
      }
    };
    for entry in entries.flatten() {
      let path = entry.path();
      if entry.file_name() == ".git" {
        continue;
      }
      // Does not follow symlinks, so a link out of the repo is skipped.
      let Ok(file_type) = entry.file_type() else {
        continue;
      };
      if !file_type.is_dir() && !file_type.is_file() {
        continue;
      }
      let rel_path = rel(&run_directory, &path);
      count(ENTRY_BYTES + rel_path.len())?;
      if file_type.is_dir() {
        dirs.push(path);
        continue;
      }
      match read_file(&path) {
        Ok(Read::Text(contents)) => {
          count(contents.len())?;
          out.files.push(FileContents {
            path: rel_path,
            contents,
          })
        }
        Ok(Read::Blob(sha256)) => out.blobs.push(Blob {
          path: rel_path,
          sha256,
        }),
        Err(e) => out.errors.push(FileContents {
          path: rel_path,
          contents: format!("Failed to read file: {e}"),
        }),
      }
    }
  }
  out.files.sort_by(|a, b| a.path.cmp(&b.path));
  out.blobs.sort_by(|a, b| a.path.cmp(&b.path));
  out.errors.sort_by(|a, b| a.path.cmp(&b.path));
  Ok(out)
}

enum Read {
  Text(String),
  Blob(String),
}

fn read_file(path: &Path) -> io::Result<Read> {
  if std::fs::metadata(path)?.len() > MAX_TEXT_BYTES {
    return sha256_file(path).map(Read::Blob);
  }
  let bytes = std::fs::read(path)?;
  match String::from_utf8(bytes) {
    Ok(text) => Ok(Read::Text(text)),
    Err(e) => {
      Ok(Read::Blob(hex::encode(Sha256::digest(e.as_bytes()))))
    }
  }
}

/// sha256 of a file's bytes, streamed.
pub fn sha256_file(path: &Path) -> io::Result<String> {
  let mut file = File::open(path)?;
  let mut hasher = Sha256::new();
  let mut buf = vec![0; 64 * 1024];
  loop {
    match file.read(&mut buf)? {
      0 => break,
      n => hasher.update(&buf[..n]),
    }
  }
  Ok(hex::encode(hasher.finalize()))
}

fn rel(root: &Path, path: &Path) -> String {
  path
    .strip_prefix(root)
    .unwrap_or(path)
    .components()
    .map(|c| c.as_os_str().to_string_lossy().to_string())
    .collect::<Vec<_>>()
    .join("/")
}

/// A fresh empty directory under the system temp dir, for tests.
#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> std::path::PathBuf {
  let dir = std::env::temp_dir()
    .join(format!("quadlet-{name}-{}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).unwrap();
  dir
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn splits_text_and_blobs() {
    let dir = test_dir("read");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join("web.container"), "[Container]\n")
      .unwrap();
    std::fs::write(dir.join("assets/logo.png"), [0x89, b'P', 0xff])
      .unwrap();
    std::fs::write(
      dir.join("assets/big.txt"),
      "a".repeat(MAX_TEXT_BYTES as usize + 1),
    )
    .unwrap();
    std::fs::write(dir.join(".git/HEAD"), "ref").unwrap();

    let read = read_stack_dir(&dir).unwrap();
    assert_eq!(
      read
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect::<Vec<_>>(),
      vec!["web.container"]
    );
    assert_eq!(
      read
        .blobs
        .iter()
        .map(|b| b.path.as_str())
        .collect::<Vec<_>>(),
      vec!["assets/big.txt", "assets/logo.png"]
    );
    assert!(read.errors.is_empty());
    assert_eq!(
      read.blobs[1].sha256,
      hex::encode(Sha256::digest([0x89, b'P', 0xff]))
    );
    assert_eq!(
      read.blobs[1].sha256,
      sha256_file(&dir.join("assets/logo.png")).unwrap()
    );
    std::fs::remove_dir_all(&dir).unwrap();
  }

  #[test]
  fn run_directory_stays_in_repo() {
    let dir = test_dir("run-directory");
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join("stacks/app")).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(dir.join("outside")).unwrap();
    let link = |target: &str, name: &str| {
      std::os::unix::fs::symlink(target, repo.join(name)).unwrap()
    };
    link("../outside", "out");
    link("stacks/app", "in");
    link(".git", "git-link");

    for (input, expected) in [
      ("", ""),
      ("/", ""),
      (".", ""),
      ("stacks/app/", "stacks/app"),
      ("./stacks/app", "stacks/app"),
      ("/stacks/app", "stacks/app"),
      ("/etc", "etc"),
      ("in", "in"),
      ("missing", "missing"),
    ] {
      assert_eq!(
        resolve_run_directory(&repo, input).unwrap(),
        repo.join(expected).components().collect::<PathBuf>(),
        "{input}"
      );
    }
    for input in [
      "..",
      "stacks/../..",
      "/../outside",
      "out",
      ".git",
      "git-link",
    ] {
      assert!(
        resolve_run_directory(&repo, input).is_err(),
        "{input}"
      );
    }
    std::fs::remove_dir_all(&dir).unwrap();
  }

  #[test]
  fn caps_text_and_file_count() {
    let dir = test_dir("cap");
    for i in 0..6 {
      std::fs::write(
        dir.join(format!("{i}.txt")),
        "a".repeat(MAX_TEXT_BYTES as usize),
      )
      .unwrap();
    }
    assert_eq!(read_stack_dir(&dir).unwrap().files.len(), 6);
    std::fs::write(
      dir.join("6.txt"),
      "a".repeat(MAX_TEXT_BYTES as usize),
    )
    .unwrap();
    assert!(read_stack_dir(&dir).is_err());
    assert_eq!(read_installed_dir(&dir).unwrap().files.len(), 7);
    std::fs::remove_dir_all(&dir).unwrap();

    // Empty files and directories count too.
    let dir = test_dir("cap-count");
    std::fs::create_dir(dir.join("empty")).unwrap();
    std::fs::write(dir.join("file"), "").unwrap();
    assert!(read_dir(&dir, 2 * ENTRY_BYTES).is_err());
    assert!(read_dir(&dir, 3 * ENTRY_BYTES).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
  }
}
