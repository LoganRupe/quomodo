//! Reading a stack directory. Core reads its own clone to list units and
//! resolve secrets; the agent reads the run directory to deploy it. Both
//! must classify files the same way, or their contents hashes disagree.

use std::{
  collections::BTreeSet,
  fs::File,
  io::{self, Read as _},
  os::unix::fs::PermissionsExt,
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

#[derive(Debug, Clone, Default)]
pub struct StackDir {
  /// UTF-8 files up to `MAX_TEXT_BYTES`, sorted by path.
  pub files: Vec<FileContents>,
  /// Every other regular file, sorted by path.
  pub blobs: Vec<Blob>,
  /// Paths among `files` and `blobs` with the owner's executable bit,
  /// the only mode bit git tracks.
  pub executable: BTreeSet<String>,
  /// Files and directories which could not be read, with the error
  /// as contents.
  pub errors: Vec<FileContents>,
  /// Symlinks which were not followed, as `path: reason`, sorted.
  pub skipped_links: Vec<String>,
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
/// skipping `.git`. A symlink is followed while its target is inside
/// `repo_root`, and its files take the link's path. Fails past
/// `MAX_STACK_BYTES`. Blocking; the agent calls it via `spawn_blocking`.
pub fn read_stack_dir(
  repo_root: &Path,
  run_directory: &Path,
) -> anyhow::Result<StackDir> {
  let repo_root = repo_root.canonicalize().with_context(|| {
    format!("Repo does not exist: {}", repo_root.display())
  })?;
  read_dir(run_directory, Links::Inside(&repo_root), MAX_STACK_BYTES)
}

/// `read_stack_dir` for a signed commit, by the rule `quomodo-sign` shows
/// its files with: a symlink is followed only along what the commit holds.
/// One that leaves the repo or enters `.git` on the way is skipped, even
/// if it comes back.
pub fn read_signed_dir(
  repo_root: &Path,
  run_directory: &Path,
) -> anyhow::Result<StackDir> {
  let repo_root = repo_root.canonicalize().with_context(|| {
    format!("Repo does not exist: {}", repo_root.display())
  })?;
  read_dir(
    run_directory,
    Links::Committed(&repo_root),
    MAX_STACK_BYTES,
  )
}

/// `read_stack_dir` for a stack already installed on the host, with no
/// limit: one from before the limit can still be stopped and destroyed.
/// Follows no symlinks: a deploy only writes regular files.
pub fn read_installed_dir(dir: &Path) -> anyhow::Result<StackDir> {
  read_dir(dir, Links::Skip, usize::MAX)
}

/// Which symlinks to follow.
#[derive(Clone, Copy)]
enum Links<'a> {
  Skip,
  /// Those that end inside this canonical path.
  Inside(&'a Path),
  /// Those that never leave it, nor enter `.git`.
  Committed(&'a Path),
}

/// Where the symlink at `link` leads, one step at a time. An error if a step
/// is not in the commit checked out at `repo_root`.
fn walk_link(
  repo_root: &Path,
  link: &Path,
) -> Result<PathBuf, String> {
  let (Some(dir), Some(name)) = (link.parent(), link.file_name())
  else {
    return Err("has no name".to_string());
  };
  let mut path = dir
    .canonicalize()
    .map_err(|e| format!("cannot resolve its directory: {e}"))?;
  let mut todo = vec![name.to_os_string()];
  let mut links = 0;
  while let Some(part) = todo.pop() {
    if part == ".." {
      if path == repo_root {
        return Err("points outside the repo".to_string());
      }
      path.pop();
      continue;
    }
    if part == ".git" {
      return Err("points inside .git".to_string());
    }
    path.push(part);
    let is_link = std::fs::symlink_metadata(&path)
      .map_err(|e| format!("cannot resolve its target: {e}"))?
      .is_symlink();
    if !is_link {
      continue;
    }
    let target = std::fs::read_link(&path)
      .map_err(|e| format!("cannot read its target: {e}"))?;
    path.pop();
    links += 1;
    if links > 40 {
      return Err("goes through too many links".to_string());
    }
    for component in target.components().rev() {
      match component {
        Component::Normal(_) | Component::ParentDir => {
          todo.push(component.as_os_str().to_os_string())
        }
        Component::CurDir => {}
        Component::RootDir | Component::Prefix(_) => {
          return Err("points outside the repo".to_string());
        }
      }
    }
  }
  Ok(path)
}

/// Where the symlink at `link` leads, or why it is not followed.
/// `run_directory` and `repo_root` are canonical, and `link` is under
/// `run_directory`.
fn resolve_link(
  repo_root: &Path,
  run_directory: &Path,
  link: &Path,
) -> Result<std::fs::FileType, String> {
  let target = link
    .canonicalize()
    .map_err(|e| format!("cannot resolve its target: {e}"))?;
  let inside = target
    .strip_prefix(repo_root)
    .map_err(|_| "points outside the repo".to_string())?;
  if inside.components().any(|c| c.as_os_str() == ".git") {
    return Err("points inside .git".to_string());
  }
  let file_type = std::fs::metadata(&target)
    .map_err(|e| format!("cannot read its target: {e}"))?
    .file_type();
  // A target holding a directory we came through leads back here. The
  // path may itself go through links, so compare where each one leads.
  let loops = file_type.is_dir()
    && link
      .ancestors()
      .skip(1)
      .take_while(|dir| dir.starts_with(run_directory))
      .filter_map(|dir| dir.canonicalize().ok())
      .any(|dir| dir.starts_with(&target));
  if loops {
    return Err("points at a directory holding it".to_string());
  }
  Ok(file_type)
}

fn read_dir(
  run_directory: &Path,
  links: Links,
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
      // It would be installed under another name than was signed.
      if matches!(links, Links::Committed(_))
        && entry.file_name().to_str().is_none()
      {
        return Err(anyhow!("{path:?}: the name is not valid UTF-8"));
      }
      let Ok(mut file_type) = entry.file_type() else {
        continue;
      };
      let followed = match links {
        Links::Inside(repo_root) if file_type.is_symlink() => {
          Some(resolve_link(repo_root, &run_directory, &path))
        }
        Links::Committed(repo_root) if file_type.is_symlink() => {
          Some(walk_link(repo_root, &path).and_then(|_| {
            resolve_link(repo_root, &run_directory, &path)
          }))
        }
        _ => None,
      };
      if let Some(followed) = followed {
        match followed {
          Ok(target) => file_type = target,
          Err(reason) => {
            let skipped =
              format!("{}: {reason}", rel(&run_directory, &path));
            count(ENTRY_BYTES + skipped.len())?;
            out.skipped_links.push(skipped);
            continue;
          }
        }
      }
      if !file_type.is_dir() && !file_type.is_file() {
        continue;
      }
      let rel_path = rel(&run_directory, &path);
      count(ENTRY_BYTES + rel_path.len())?;
      if file_type.is_dir() {
        dirs.push(path);
        continue;
      }
      if std::fs::metadata(&path)
        .is_ok_and(|m| m.permissions().mode() & 0o100 != 0)
      {
        out.executable.insert(rel_path.clone());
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
  out.skipped_links.sort();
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
  fn reads_the_owners_executable_bit() {
    let dir = test_dir("executable");
    for (name, contents, mode) in [
      ("run.sh", &b"#!/bin/sh\n"[..], 0o755),
      ("tool.bin", &[0xff, 0xfe][..], 0o700),
      ("plain.txt", &b"text"[..], 0o644),
      ("group.txt", &b"text"[..], 0o654),
    ] {
      let path = dir.join(name);
      std::fs::write(&path, contents).unwrap();
      std::fs::set_permissions(
        &path,
        std::fs::Permissions::from_mode(mode),
      )
      .unwrap();
    }
    // A link counts as the file it leads to.
    std::os::unix::fs::symlink("run.sh", dir.join("link.sh"))
      .unwrap();
    std::os::unix::fs::symlink("plain.txt", dir.join("link.txt"))
      .unwrap();
    assert_eq!(
      read_stack_dir(&dir, &dir)
        .unwrap()
        .executable
        .iter()
        .collect::<Vec<_>>(),
      ["link.sh", "run.sh", "tool.bin"]
    );
    std::fs::remove_dir_all(&dir).unwrap();
  }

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

    let read = read_stack_dir(&dir, &dir).unwrap();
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

  // macOS takes no such name.
  #[cfg(target_os = "linux")]
  #[test]
  fn signed_names_are_installed_as_they_are() {
    use std::os::unix::ffi::OsStrExt;

    let dir = test_dir("names");
    let name = std::ffi::OsStr::from_bytes(b"web\xff.container");
    std::fs::write(dir.join(name), "[Container]\n").unwrap();
    assert_eq!(read_stack_dir(&dir, &dir).unwrap().files.len(), 1);
    let e = read_signed_dir(&dir, &dir).unwrap_err().to_string();
    assert!(e.contains("not valid UTF-8"), "{e}");
    std::fs::remove_dir_all(&dir).unwrap();
  }

  #[test]
  fn follows_links_inside_the_repo() {
    let dir = test_dir("links");
    let repo = dir.join("repo");
    for d in
      ["repo/app/sub", "repo/relay/conf", "repo/.git", "outside"]
    {
      std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    for (path, contents) in [
      ("repo/app/app.container", "app"),
      ("repo/relay/relay.container", "relay"),
      ("repo/relay/conf/main.cf", "cf"),
      ("repo/.git/config", "token"),
      ("outside/secret", "secret"),
    ] {
      std::fs::write(dir.join(path), contents).unwrap();
    }
    std::fs::write(repo.join("relay/logo.png"), [0x89, 0xff])
      .unwrap();
    for (target, link) in [
      ("../relay", "app/relay"),
      ("../relay/conf/main.cf", "app/main.cf"),
      // Two hops: the second one leaves the repo.
      ("../../outside", "relay/out"),
      ("../../outside/secret", "app/secret"),
      ("../.git", "app/git"),
      ("../.git/config", "app/git-config"),
      ("../not-checked-out", "app/dangling"),
      (".", "app/self"),
      ("self-link", "app/self-link"),
      ("..", "app/sub/up"),
      ("../..", "app/sub/root"),
      // relay -> app -> relay
      ("../app", "relay/back"),
    ] {
      std::os::unix::fs::symlink(target, repo.join(link)).unwrap();
    }

    let app = repo.join("app");
    let read = read_stack_dir(&repo, &app).unwrap();
    let files = read
      .files
      .iter()
      .map(|f| (f.path.as_str(), f.contents.as_str()))
      .collect::<Vec<_>>();
    assert_eq!(
      files,
      vec![
        ("app.container", "app"),
        ("main.cf", "cf"),
        ("relay/conf/main.cf", "cf"),
        ("relay/relay.container", "relay"),
      ]
    );
    assert_eq!(read.blobs.len(), 1);
    assert_eq!(read.blobs[0].path, "relay/logo.png");
    assert!(read.errors.is_empty());
    let skipped = read
      .skipped_links
      .iter()
      .map(|s| s.split(": ").next().unwrap())
      .collect::<Vec<_>>();
    assert_eq!(
      skipped,
      vec![
        "dangling",
        "git-config",
        "git",
        "relay/back",
        "relay/out",
        "secret",
        "self-link",
        "self",
        "sub/root",
        "sub/up",
      ]
    );

    // A signed commit's links are followed the same way, except one that
    // leaves what was committed and comes back.
    let signed = read_signed_dir(&repo, &app).unwrap();
    assert_eq!(signed.files.len(), read.files.len());
    assert_eq!(signed.blobs, read.blobs);
    assert_eq!(signed.skipped_links.len(), skipped.len());
    for (name, target) in [
      ("through-git", "../.git/../relay/relay.container".into()),
      ("above", "../../repo/relay/relay.container".into()),
      ("absolute", repo.join("relay/relay.container")),
    ] {
      let link = app.join(name);
      std::os::unix::fs::symlink(target, &link).unwrap();
      let files = read_stack_dir(&repo, &app).unwrap().files.len();
      assert_eq!(files, read.files.len() + 1, "{name}");
      let signed = read_signed_dir(&repo, &app).unwrap();
      assert_eq!(signed.files.len(), read.files.len(), "{name}");
      std::fs::remove_file(link).unwrap();
    }

    // An installed stack's directory follows none.
    let installed = read_installed_dir(&app).unwrap();
    assert_eq!(installed.files.len(), 1);
    assert!(installed.blobs.is_empty());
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
    assert_eq!(read_stack_dir(&dir, &dir).unwrap().files.len(), 6);
    std::fs::write(
      dir.join("6.txt"),
      "a".repeat(MAX_TEXT_BYTES as usize),
    )
    .unwrap();
    assert!(read_stack_dir(&dir, &dir).is_err());
    assert_eq!(read_installed_dir(&dir).unwrap().files.len(), 7);
    std::fs::remove_dir_all(&dir).unwrap();

    // Empty files and directories count too.
    let dir = test_dir("cap-count");
    std::fs::create_dir(dir.join("empty")).unwrap();
    std::fs::write(dir.join("file"), "").unwrap();
    let read = |max| read_dir(&dir, Links::Skip, max);
    assert!(read(2 * ENTRY_BYTES).is_err());
    assert!(read(3 * ENTRY_BYTES).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
  }
}
