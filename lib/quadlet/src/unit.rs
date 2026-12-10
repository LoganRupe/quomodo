//! Parsing of quadlet unit files.
//!
//! Quadlet files are systemd-style INI: `[Section]` headers and `Key=Value`
//! lines, `#` / `;` comments, keys may repeat.

use std::{
  collections::{BTreeMap, BTreeSet},
  time::Duration,
};

use komodo_client::entities::stack::{QuadletKind, QuadletUnit};

use crate::ignore::IgnoreRules;

/// A unit file parsed far enough for deploy planning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedUnit {
  pub unit: QuadletUnit,
  /// Other unit files this one references (`Pod=`, `Network=x.network`, ...).
  pub deps: Vec<String>,
  /// Podman secret names referenced with `Secret=`.
  pub secrets: Vec<String>,
  /// Files or directories inside the stack directory this unit reads at
  /// start: relative `Volume=` bind-mount sources, and for a `.build` its
  /// `File=`, `IgnoreFile=` and build context. Relative to the stack
  /// directory; an empty string is the whole stack directory.
  pub mounts: Vec<String>,
  /// For a `.build`: the inputs inside the stack directory.
  pub build: Option<BuildInputs>,
  /// `[Service]` `TimeoutStartSec=`, if set. `Duration::MAX` for
  /// `infinity` or `0`, which systemd reads as no timeout.
  pub start_timeout: Option<Duration>,
  /// `[Service]` `Type=oneshot`: `systemctl start` returns when it has
  /// run, and it is inactive after unless `RemainAfterExit=yes`.
  pub oneshot: bool,
}

impl ParsedUnit {
  /// A one-shot that is inactive once it has run, like a backup a timer
  /// starts. A deploy leaves starting it to whatever starts it.
  pub fn runs_and_exits(&self) -> bool {
    self.unit.runs_and_exits
  }

  /// Whether a change to the stack file at `path` affects this unit.
  /// `files` is the stack's text files by path, for a `.build`'s ignore
  /// file.
  pub fn reads(
    &self,
    path: &str,
    files: &BTreeMap<String, String>,
  ) -> bool {
    if !self.mounts.iter().any(|m| covers(m, path)) {
      return false;
    }
    match &self.build {
      Some(build) => build.reads(path, files),
      None => true,
    }
  }
}

/// A `.build`'s inputs, relative to the stack directory. None where the
/// value is absent or points outside the stack directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildInputs {
  /// The build context directory; empty for the whole stack directory.
  pub context: Option<String>,
  /// `File=`
  pub file: Option<String>,
  /// `IgnoreFile=`. Without it podman reads `.containerignore`, else
  /// `.dockerignore`, from the context root.
  pub ignore_file: Option<String>,
}

impl BuildInputs {
  fn mounts(&self) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(context) = &self.context {
      out.push(context.clone());
    }
    for path in [&self.file, &self.ignore_file].into_iter().flatten()
    {
      if !out.iter().any(|c| covers(c, path)) {
        out.push(path.clone());
      }
    }
    out
  }

  /// The ignore file podman reads, if it exists in `files`.
  pub fn active_ignore_file(
    &self,
    files: &BTreeMap<String, String>,
  ) -> Option<String> {
    if let Some(file) = &self.ignore_file {
      return Some(file.clone());
    }
    let context = self.context.as_deref()?;
    [".containerignore", ".dockerignore"]
      .into_iter()
      .filter_map(|name| join(context, name))
      .find(|path| files.contains_key(path))
  }

  /// Whether the build sees the stack file at `path`. The Containerfile
  /// and the ignore file always count, as podman reads both even when a
  /// pattern excludes them.
  pub fn reads(
    &self,
    path: &str,
    files: &BTreeMap<String, String>,
  ) -> bool {
    let ignore_file = self.active_ignore_file(files);
    if self.file.as_deref() == Some(path)
      || ignore_file.as_deref() == Some(path)
    {
      return true;
    }
    let Some(context) = self.context.as_deref() else {
      return false;
    };
    let Some(rel) = relative_to(context, path) else {
      return false;
    };
    if self.file.is_none()
      && matches!(rel, "Containerfile" | "Dockerfile")
    {
      return true;
    }
    match ignore_file.and_then(|f| files.get(&f)) {
      Some(rules) => !IgnoreRules::parse(rules).excludes(rel),
      None => true,
    }
  }
}

/// `path` relative to `dir`, if it is under it.
fn relative_to<'a>(dir: &str, path: &'a str) -> Option<&'a str> {
  if dir.is_empty() {
    return Some(path);
  }
  path.strip_prefix(dir)?.strip_prefix('/')
}

/// The quadlet section holding the object keys for this kind.
pub fn section_name(kind: QuadletKind) -> &'static str {
  match kind {
    QuadletKind::Container => "Container",
    QuadletKind::Pod => "Pod",
    QuadletKind::Network => "Network",
    QuadletKind::Volume => "Volume",
    QuadletKind::Build => "Build",
    QuadletKind::Image => "Image",
    QuadletKind::Kube => "Kube",
  }
}

/// The file name without directories.
pub fn base_name(path: &str) -> &str {
  path.rsplit('/').next().unwrap_or(path)
}

/// The directory holding a stack file, relative to the stack directory.
/// Empty for a file at the top level.
pub fn dir_name(path: &str) -> &str {
  path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

/// Whether a changed stack file at `path` falls under `mount`
/// (see `ParsedUnit::mounts`).
pub fn covers(mount: &str, path: &str) -> bool {
  mount.is_empty()
    || path == mount
    || path.strip_prefix(mount).is_some_and(|r| r.starts_with('/'))
}

pub fn stem(file_name: &str) -> &str {
  file_name
    .rsplit_once('.')
    .map(|(s, _)| s)
    .unwrap_or(file_name)
}

/// Every `Key=` value in `[Section]`, in file order.
pub fn get_values<'a>(
  contents: &'a str,
  section: &str,
  key: &str,
) -> Vec<&'a str> {
  let mut in_section = false;
  let mut out = Vec::new();
  for line in contents.lines() {
    let line = line.trim();
    if line.is_empty()
      || line.starts_with('#')
      || line.starts_with(';')
    {
      continue;
    }
    if let Some(header) = line.strip_prefix('[') {
      in_section = header.trim_end_matches(']').trim() == section;
      continue;
    }
    if !in_section {
      continue;
    }
    if let Some((k, v)) = line.split_once('=')
      && k.trim() == key
    {
      out.push(v.trim());
    }
  }
  out
}

pub fn get_value<'a>(
  contents: &'a str,
  section: &str,
  key: &str,
) -> Option<&'a str> {
  get_values(contents, section, key).into_iter().next()
}

/// Parse a unit file. Returns None if the file name is not a quadlet unit.
pub fn parse_unit(path: &str, contents: &str) -> Option<ParsedUnit> {
  let file_name = base_name(path);
  let kind = QuadletKind::from_file_name(file_name)?;
  let unit_dir = dir_name(path);
  let stem = stem(file_name);
  let section = section_name(kind);
  let default_name = format!("systemd-{stem}");

  let mut deps = Vec::new();
  let mut mounts = Vec::new();
  let mut build = None;
  let mut image = String::new();
  let mut tags = Vec::new();
  let mut pod = None;

  let name = match kind {
    QuadletKind::Container => {
      image = get_value(contents, section, "Image")
        .unwrap_or_default()
        .to_string();
      if image.ends_with(".image") || image.ends_with(".build") {
        deps.push(image.clone());
      }
      if let Some(p) = get_value(contents, section, "Pod") {
        pod = Some(p.to_string());
        deps.push(p.to_string());
      }
      get_value(contents, section, "ContainerName")
        .map(str::to_string)
        .unwrap_or(default_name)
    }
    QuadletKind::Pod => get_value(contents, section, "PodName")
      .map(str::to_string)
      .unwrap_or(default_name),
    QuadletKind::Network => {
      get_value(contents, section, "NetworkName")
        .map(str::to_string)
        .unwrap_or(default_name)
    }
    QuadletKind::Volume => get_value(contents, section, "VolumeName")
      .map(str::to_string)
      .unwrap_or(default_name),
    QuadletKind::Image => {
      image = get_value(contents, section, "Image")
        .unwrap_or_default()
        .to_string();
      image.clone()
    }
    QuadletKind::Build => {
      let inputs = build_inputs(contents, unit_dir);
      mounts.extend(inputs.mounts());
      build = Some(inputs);
      tags = get_values(contents, section, "ImageTag")
        .into_iter()
        .map(str::to_string)
        .collect();
      tags
        .first()
        .cloned()
        .unwrap_or_else(|| format!("localhost/{stem}"))
    }
    QuadletKind::Kube => stem.to_string(),
  };

  // Network= / Volume= references to other quadlet units.
  for value in get_values(contents, section, "Network") {
    let target = value.split(':').next().unwrap_or(value);
    if target.ends_with(".network") {
      deps.push(target.to_string());
    }
  }
  for value in get_values(contents, section, "Volume") {
    let target = value.split(':').next().unwrap_or(value);
    if target.ends_with(".volume") {
      deps.push(target.to_string());
    } else if let Some(rel) = relative_mount(target)
      && let Some(rel) = join(unit_dir, &rel)
    {
      mounts.push(rel);
    }
  }

  let secrets = get_values(contents, section, "Secret")
    .into_iter()
    .map(|value| {
      value.split(',').next().unwrap_or(value).trim().to_string()
    })
    .filter(|s| !s.is_empty())
    .collect();

  // systemd takes the last value of each.
  let oneshot = get_values(contents, "Service", "Type").last()
    == Some(&"oneshot");
  let remain_after_exit =
    get_values(contents, "Service", "RemainAfterExit")
      .last()
      .is_some_and(|v| {
        matches!(
          v.to_ascii_lowercase().as_str(),
          "yes" | "true" | "1" | "on"
        )
      });

  Some(ParsedUnit {
    unit: QuadletUnit {
      file: path.to_string(),
      kind,
      service: kind.service_name(stem),
      name,
      image,
      pod,
      runs_and_exits: oneshot && !remain_after_exit,
      tags,
    },
    deps,
    secrets,
    mounts,
    build,
    start_timeout: get_value(contents, "Service", "TimeoutStartSec")
      .and_then(parse_timespan),
    oneshot,
  })
}

/// A systemd time span (`90`, `15min`, `1h 30s`, `2min30s`) as a
/// duration. `infinity` and `0` are `Duration::MAX`, as systemd reads
/// them as no timeout. None when it does not parse.
pub fn parse_timespan(value: &str) -> Option<Duration> {
  let value = value.trim();
  if value == "infinity" {
    return Some(Duration::MAX);
  }
  let mut total = 0f64;
  let mut rest = value;
  let mut any = false;
  while !rest.is_empty() {
    rest = rest.trim_start();
    let num_len = rest
      .find(|c: char| !(c.is_ascii_digit() || c == '.'))
      .unwrap_or(rest.len());
    if num_len == 0 {
      return None;
    }
    let number = rest[..num_len].parse::<f64>().ok()?;
    rest = rest[num_len..].trim_start();
    let unit_len = rest
      .find(|c: char| !c.is_ascii_alphabetic())
      .unwrap_or(rest.len());
    let seconds = match &rest[..unit_len] {
      "" | "s" | "sec" | "second" | "seconds" => 1.0,
      "us" | "usec" => 1e-6,
      "ms" | "msec" => 1e-3,
      "m" | "min" | "minute" | "minutes" => 60.0,
      "h" | "hr" | "hour" | "hours" => 3600.0,
      "d" | "day" | "days" => 86400.0,
      "w" | "week" | "weeks" => 604800.0,
      _ => return None,
    };
    total += number * seconds;
    rest = &rest[unit_len..];
    any = true;
  }
  if !any {
    return None;
  }
  if total == 0.0 {
    return Some(Duration::MAX);
  }
  Some(Duration::from_secs_f64(total))
}

/// How long to wait on `systemctl start` / `restart` for `units`: the
/// longest `TimeoutStartSec=` among them plus a minute, so systemd's own
/// timeout fires first and its error reaches the log, and at least
/// `floor`. A first start that pulls an image, or re-owns its layers for
/// a new user namespace, can take many minutes; a unit that allows it
/// should not be cut short by the agent.
pub fn start_timeout<'a>(
  units: impl IntoIterator<Item = &'a ParsedUnit>,
  floor: Duration,
) -> Duration {
  units
    .into_iter()
    .filter_map(|u| u.start_timeout)
    .map(|t| t.saturating_add(Duration::from_secs(60)))
    .fold(floor, Duration::max)
}

/// Whether a deploy or PullStack should `podman pull` this unit's image.
/// Only a `.container` with a plain image reference, and never one that
/// can't come from a registry: a `localhost/` image, or the tag a `.build`
/// in `units` makes. The second catches `Image=<tag>` written where
/// `Image=<name>.build` was meant; the pull would fail and stop the deploy.
pub fn should_pull(unit: &QuadletUnit, units: &[ParsedUnit]) -> bool {
  unit.kind == QuadletKind::Container
    && !unit.image.is_empty()
    && !unit.image.ends_with(".image")
    && !unit.image.ends_with(".build")
    && !unit.image.trim().starts_with("localhost/")
    && build_making(&unit.image, units).is_none()
}

/// `(container file, build file)` for each `.container` whose `Image=` is
/// the tag a `.build` in the stack makes rather than the `.build` itself.
/// Quadlet only builds the image first when `Image=` names the `.build`.
pub fn build_tag_mismatches(
  units: &[ParsedUnit],
) -> Vec<(String, String)> {
  units
    .iter()
    .filter(|u| u.unit.kind == QuadletKind::Container)
    .filter_map(|u| {
      let build = build_making(&u.unit.image, units)?;
      Some((u.unit.file.clone(), base_name(&build.file).to_string()))
    })
    .collect()
}

/// The `.build` unit whose image tag is `image`, if any.
fn build_making<'a>(
  image: &str,
  units: &'a [ParsedUnit],
) -> Option<&'a QuadletUnit> {
  if image.is_empty() {
    return None;
  }
  let image = normalize_image(image);
  units.iter().map(|u| &u.unit).find(|u| {
    u.kind == QuadletKind::Build
      && build_tags(u).any(|tag| normalize_image(tag) == image)
  })
}

/// Every image tag a `.build` unit makes: each `ImageTag=`, or its `name`
/// when there is none.
pub fn build_tags(unit: &QuadletUnit) -> impl Iterator<Item = &str> {
  let name = unit.tags.is_empty().then_some(unit.name.as_str());
  unit.tags.iter().map(String::as_str).chain(name)
}

/// An image reference as podman stores a local build: a name with no
/// registry gets `localhost/`, and no tag or digest means `:latest`.
pub fn normalize_image(image: &str) -> String {
  let image = image.trim();
  let (first, _) = image.split_once('/').unwrap_or(("", image));
  let has_registry = first == "localhost"
    || first.contains('.')
    || first.contains(':');
  let name = if has_registry {
    image.to_string()
  } else {
    format!("localhost/{image}")
  };
  let last = name.rsplit('/').next().unwrap_or_default();
  if last.contains(':') || last.contains('@') {
    name
  } else {
    format!("{name}:latest")
  }
}

/// Unit files the stack's units reference (`Network=x.network`,
/// `Pod=`, `Volume=x.volume`, `Image=x.image` / `.build`) that the stack
/// does not have itself: another stack on the host must provide them.
pub fn external_deps(units: &[ParsedUnit]) -> BTreeSet<String> {
  let own = units
    .iter()
    .map(|u| base_name(&u.unit.file).to_string())
    .collect::<BTreeSet<_>>();
  units
    .iter()
    .flat_map(|u| u.deps.iter())
    .map(|d| base_name(d).to_string())
    .filter(|d| !own.contains(d))
    .collect()
}

/// A `Volume=` source that lives inside the stack directory:
/// quadlet resolves relative sources against the unit's directory.
/// Absolute paths, systemd specifiers and named volumes are not.
fn relative_mount(source: &str) -> Option<String> {
  let source = source.trim();
  if source.is_empty()
    || source.starts_with('/')
    || source.starts_with('%')
    || source.starts_with('$')
  {
    return None;
  }
  let rel = source.strip_prefix("./").unwrap_or(source);
  // A bare word with no slash or dot is a named volume, not a path.
  if !source.starts_with("./")
    && !rel.contains('/')
    && !rel.contains('.')
  {
    return None;
  }
  Some(rel.trim_end_matches('/').to_string())
}

/// What a `.build` reads from the stack directory, as quadlet resolves it
/// (checked against `podman-system-generator --dryrun`, podman 5.7):
/// - `SetWorkingDirectory=unit`: context is the unit's directory.
/// - `SetWorkingDirectory=file`: context is the directory of `File=`,
///   itself relative to the unit's directory.
/// - `SetWorkingDirectory=<relative path>`: context is that path under
///   the unit's directory.
/// - A relative `File=` counts too, in case it sits outside the context.
/// - A relative `IgnoreFile=` resolves against the service's working
///   directory: the directory of `File=` for `SetWorkingDirectory=file`,
///   the unit's directory otherwise. Without `SetWorkingDirectory=` there
///   is none, so it is outside the stack directory.
///
/// Absolute paths, URLs and specifiers are outside the stack directory.
fn build_inputs(contents: &str, unit_dir: &str) -> BuildInputs {
  let local = |dir: &str, value: &str| {
    relative_path(value).and_then(|rel| join(dir, rel))
  };
  let file = get_value(contents, "Build", "File")
    .and_then(|f| local(unit_dir, f));
  let working_dir =
    get_value(contents, "Build", "SetWorkingDirectory");
  let context = match working_dir {
    Some("unit") => Some(unit_dir.to_string()),
    Some("file") => file.as_deref().map(|f| dir_name(f).to_string()),
    Some(other) => local(unit_dir, other),
    None => None,
  };
  let ignore_file = match working_dir {
    Some("file") => file.as_deref().map(dir_name),
    Some(_) => Some(unit_dir),
    None => None,
  }
  .and_then(|dir| {
    get_value(contents, "Build", "IgnoreFile")
      .and_then(|f| local(dir, f))
  });
  BuildInputs {
    context,
    file,
    ignore_file,
  }
}

/// A path value quadlet resolves against the unit's directory.
fn relative_path(value: &str) -> Option<&str> {
  let value = value.trim();
  if value.is_empty()
    || value.starts_with('/')
    || value.starts_with('%')
    || value.starts_with('$')
    || value.contains("://")
  {
    return None;
  }
  Some(value)
}

/// `rel` under `dir`, both relative to the stack directory, with `.` and
/// `..` resolved. None if it climbs out of the stack directory.
fn join(dir: &str, rel: &str) -> Option<String> {
  let mut parts = Vec::new();
  for part in dir.split('/').chain(rel.split('/')) {
    match part {
      "" | "." => {}
      ".." => {
        parts.pop()?;
      }
      part => parts.push(part),
    }
  }
  Some(parts.join("/"))
}

/// One line per unit of a stack whose systemd service another installed
/// quadlet file already generates. Quadlet names every service after its
/// file name alone, so `web.container` in two stacks on one host is one
/// `web.service`, and `Network=app.network` could mean either stack's.
/// `installed` is every quadlet file outside the stack's own directory, as
/// (where it is, file name).
pub fn name_collisions<'a>(
  units: &[ParsedUnit],
  installed: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<String> {
  let mut taken = BTreeMap::new();
  for (owner, file) in installed {
    let file = base_name(file);
    if let Some(kind) = QuadletKind::from_file_name(file) {
      taken
        .entry(kind.service_name(stem(file)))
        .or_insert((owner, file));
    }
  }
  units
    .iter()
    .filter_map(|u| {
      let (owner, file) = taken.get(&u.unit.service)?;
      Some(format!(
        "{}: {} is already {file}'s in {owner}",
        u.unit.file, u.unit.service
      ))
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn stack(files: &[(&str, &str)]) -> Vec<ParsedUnit> {
    files
      .iter()
      .map(|(name, contents)| parse_unit(name, contents).unwrap())
      .collect()
  }

  #[test]
  fn pulls_only_images_a_registry_can_serve() {
    let units = stack(&[
      ("web.build", "[Build]\nImageTag=localhost/web:alpine\n"),
      ("plain.build", "[Build]\nFile=Containerfile\n"),
      ("short.build", "[Build]\nImageTag=short\n"),
      ("a.container", "[Container]\nImage=localhost/web:alpine\n"),
      ("b.container", "[Container]\nImage=localhost/plain\n"),
      ("c.container", "[Container]\nImage=short:latest\n"),
      ("d.container", "[Container]\nImage=web.build\n"),
      ("e.container", "[Container]\nImage=db.image\n"),
      ("f.container", "[Container]\nImage=localhost/other\n"),
      (
        "g.container",
        "[Container]\nImage=docker.io/library/nginx\n",
      ),
      ("h.container", "[Container]\nImage=nginx:alpine\n"),
      (
        "i.container",
        "[Container]\nImage=registry.example.com:5000/web:alpine\n",
      ),
    ]);
    let pulled = units
      .iter()
      .filter(|u| should_pull(&u.unit, &units))
      .map(|u| u.unit.file.as_str())
      .collect::<Vec<_>>();
    assert_eq!(
      pulled,
      vec!["g.container", "h.container", "i.container"]
    );
  }

  #[test]
  fn flags_a_container_naming_a_build_tag() {
    let units = stack(&[
      ("web.build", "[Build]\nImageTag=localhost/web:alpine\n"),
      ("plain.build", "[Build]\nFile=Containerfile\n"),
      ("a.container", "[Container]\nImage=localhost/web:alpine\n"),
      ("b.container", "[Container]\nImage=localhost/plain:latest\n"),
      ("c.container", "[Container]\nImage=web.build\n"),
      ("d.container", "[Container]\nImage=localhost/web:other\n"),
    ]);
    assert_eq!(
      build_tag_mismatches(&units),
      vec![
        ("a.container".to_string(), "web.build".to_string()),
        ("b.container".to_string(), "plain.build".to_string()),
      ]
    );
  }

  #[test]
  fn reads_oneshot_from_the_last_type() {
    let oneshot =
      |c: &str| parse_unit("b.container", c).unwrap().oneshot;
    assert!(oneshot(
      "[Container]\nImage=x\n[Service]\nType=oneshot\n"
    ));
    assert!(!oneshot(
      "[Container]\nImage=x\n[Service]\nType=oneshot\nType=notify\n"
    ));
    assert!(!oneshot("[Container]\nImage=x\nType=oneshot\n"));
    assert!(!oneshot("[Container]\nImage=x\n"));
    let exits = |c: &str| {
      parse_unit("b.container", c).unwrap().runs_and_exits()
    };
    assert!(exits("[Container]\nImage=x\n[Service]\nType=oneshot\n"));
    assert!(!exits(
      "[Container]\nImage=x\n[Service]\nType=oneshot\nRemainAfterExit=yes\n"
    ));
    assert!(exits(
      "[Container]\nImage=x\n[Service]\nType=oneshot\nRemainAfterExit=yes\nRemainAfterExit=no\n"
    ));
  }

  const WEB: &str = "[Unit]\nDescription=web\n\n[Container]\nImage=docker.io/library/nginx:latest\nContainerName=web\nPod=app.pod\nNetwork=app.network\nVolume=data.volume:/data\nVolume=/etc/localtime:/etc/localtime:ro\nSecret=DB_PASSWORD,type=env,target=DB_PASSWORD\nSecret=app-config,type=mount,target=/etc/app.yml\n\n[Install]\nWantedBy=multi-user.target\n";

  #[test]
  fn parses_container_unit() {
    let parsed = parse_unit("web.container", WEB).unwrap();
    assert_eq!(parsed.unit.kind, QuadletKind::Container);
    assert_eq!(parsed.unit.service, "web.service");
    assert_eq!(parsed.unit.name, "web");
    assert_eq!(parsed.unit.image, "docker.io/library/nginx:latest");
    assert_eq!(parsed.unit.pod.as_deref(), Some("app.pod"));
    assert_eq!(
      parsed.deps,
      vec!["app.pod", "app.network", "data.volume"]
    );
    assert_eq!(parsed.secrets, vec!["DB_PASSWORD", "app-config"]);
    assert!(parsed.mounts.is_empty());
  }

  #[test]
  fn records_relative_bind_mounts() {
    let unit = "[Container]\nImage=x\nVolume=./Caddyfile:/etc/caddy/Caddyfile:ro\nVolume=config/:/config\nVolume=named:/data\nVolume=/abs/path:/abs\nVolume=%h/x:/x\n";
    let parsed = parse_unit("caddy.container", unit).unwrap();
    assert_eq!(parsed.mounts, vec!["Caddyfile", "config"]);
  }

  #[test]
  fn bind_mounts_resolve_against_the_unit_directory() {
    let unit = "[Container]\nImage=x\nVolume=./conf:/c\nVolume=../shared/a.yml:/a\nVolume=../../out:/o\n";
    let parsed = parse_unit("web/web.container", unit).unwrap();
    assert_eq!(parsed.mounts, vec!["web/conf", "shared/a.yml"]);
  }

  #[test]
  fn build_context_counts_as_mounts() {
    let inputs = |path: &str, body: &str| {
      parse_unit(
        path,
        &format!("[Build]\nImageTag=localhost/a\n{body}"),
      )
      .unwrap()
      .mounts
    };
    assert_eq!(
      inputs(
        "app.build",
        "SetWorkingDirectory=unit\nFile=Dockerfile\n"
      ),
      vec![""]
    );
    assert_eq!(
      inputs("sub/app.build", "SetWorkingDirectory=unit\n"),
      vec!["sub"]
    );
    assert_eq!(
      inputs(
        "app.build",
        "File=docker/Containerfile\nSetWorkingDirectory=file\n"
      ),
      vec!["docker"]
    );
    assert_eq!(
      inputs(
        "app.build",
        "SetWorkingDirectory=src\nFile=Dockerfile\n"
      ),
      vec!["src", "Dockerfile"]
    );
    assert_eq!(
      inputs(
        "app.build",
        "SetWorkingDirectory=https://git.example/x.git\nFile=/abs/Dockerfile\n"
      ),
      Vec::<String>::new()
    );
    assert_eq!(
      inputs(
        "app.build",
        "SetWorkingDirectory=unit\nIgnoreFile=../outside\n"
      ),
      vec![""]
    );
    assert_eq!(
      inputs(
        "sub/app.build",
        "SetWorkingDirectory=ctx\nIgnoreFile=.ign\n"
      ),
      vec!["sub/ctx", "sub/.ign"]
    );
    assert!(covers("", "anything/at/all"));
    assert!(covers("src", "src/main.go"));
    assert!(!covers("src", "srcs/main.go"));
  }

  #[test]
  fn default_names_and_services() {
    let pod = parse_unit("app.pod", "[Pod]\n").unwrap();
    assert_eq!(pod.unit.service, "app-pod.service");
    assert_eq!(pod.unit.name, "systemd-app");
    let net = parse_unit(
      "sub/app.network",
      "[Network]\nSubnet=10.1.0.0/24\n",
    )
    .unwrap();
    assert_eq!(net.unit.service, "app-network.service");
    assert_eq!(net.unit.file, "sub/app.network");
    assert!(parse_unit("config.yml", "a: 1").is_none());
    let c =
      parse_unit("db.container", "[Container]\nImage=db.build\n")
        .unwrap();
    assert_eq!(c.unit.name, "systemd-db");
    assert_eq!(c.deps, vec!["db.build"]);
  }

  #[test]
  fn build_reads_respects_the_ignore_file() {
    let files = |list: &[(&str, &str)]| {
      list
        .iter()
        .map(|(p, c)| (p.to_string(), c.to_string()))
        .collect::<BTreeMap<_, _>>()
    };
    let unit = parse_unit(
      "app.build",
      "[Build]\nSetWorkingDirectory=app\nFile=app/Containerfile\n",
    )
    .unwrap();
    let docker = files(&[(
      "app/.dockerignore",
      "*.md\nContainerfile\n.dockerignore\n",
    )]);
    assert!(unit.reads("app/main.go", &docker));
    assert!(!unit.reads("app/README.md", &docker));
    // podman reads these even when a pattern excludes them.
    assert!(unit.reads("app/Containerfile", &docker));
    assert!(unit.reads("app/.dockerignore", &docker));
    assert!(!unit.reads("other/main.go", &docker));

    // .containerignore wins over .dockerignore.
    let both = files(&[
      ("app/.dockerignore", "*.md\n"),
      ("app/.containerignore", "*.go\n"),
    ]);
    assert!(unit.reads("app/README.md", &both));
    assert!(!unit.reads("app/main.go", &both));
    // Neither file: everything in the context counts.
    assert!(unit.reads("app/README.md", &files(&[])));

    // IgnoreFile= overrides both, and may sit outside the context.
    let custom = parse_unit(
      "app.build",
      "[Build]\nSetWorkingDirectory=app\nIgnoreFile=build.ignore\n",
    )
    .unwrap();
    let with_custom = files(&[
      ("build.ignore", "tests\n"),
      ("app/.containerignore", "*\n"),
    ]);
    assert!(custom.reads("app/src/lib.rs", &with_custom));
    assert!(!custom.reads("app/tests/a.rs", &with_custom));
    assert!(custom.reads("build.ignore", &with_custom));
    assert!(custom.reads("app/Containerfile", &with_custom));
  }

  #[test]
  fn name_collisions_across_stacks() {
    let units = [
      parse_unit("web.container", "[Container]\nImage=x\n").unwrap(),
      parse_unit("net/app.network", "[Network]\n").unwrap(),
      parse_unit("db.container", "[Container]\nImage=x\n").unwrap(),
    ];
    let installed = [
      ("stack 'other'", "web.container"),
      ("stack 'other'", "deep/app.network"),
      ("stack 'kube'", "db.kube"),
      ("stack 'other'", "README.md"),
      ("stack 'other'", "db.pod"),
    ];
    assert_eq!(
      name_collisions(&units, installed),
      vec![
        "web.container: web.service is already web.container's in stack 'other'",
        "net/app.network: app-network.service is already app.network's in stack 'other'",
        "db.container: db.service is already db.kube's in stack 'kube'",
      ]
    );
    assert!(name_collisions(&units, [("x", "web.pod")]).is_empty());
  }

  #[test]
  fn timespans() {
    for (v, secs) in [
      ("90", Some(90.0)),
      ("900s", Some(900.0)),
      ("15min", Some(900.0)),
      ("1h 30s", Some(3630.0)),
      ("2min30s", Some(150.0)),
      ("500ms", Some(0.5)),
    ] {
      assert_eq!(
        parse_timespan(v).map(|d| d.as_secs_f64()),
        secs,
        "{v}"
      );
    }
    assert_eq!(parse_timespan("infinity"), Some(Duration::MAX));
    assert_eq!(parse_timespan("0"), Some(Duration::MAX));
    assert_eq!(parse_timespan("soon"), None);
    assert_eq!(parse_timespan(""), None);
  }

  #[test]
  fn start_timeouts_and_external_deps() {
    let units = [
      parse_unit(
        "web.container",
        "[Container]\nImage=x\nNetwork=app.network\nNetwork=other.network\n[Service]\nTimeoutStartSec=900\n",
      )
      .unwrap(),
      parse_unit("app.network", "[Network]\n").unwrap(),
      parse_unit(
        "job.container",
        "[Container]\nImage=x\nPod=shared.pod\nVolume=data.volume:/d\n",
      )
      .unwrap(),
    ];
    let floor = Duration::from_secs(600);
    assert_eq!(
      start_timeout(&units, floor),
      Duration::from_secs(960)
    );
    assert_eq!(start_timeout(&units[1..], floor), floor);
    let forever = parse_unit(
      "x.container",
      "[Container]\nImage=x\n[Service]\nTimeoutStartSec=infinity\n",
    )
    .unwrap();
    assert_eq!(start_timeout([&forever], floor), Duration::MAX);
    assert_eq!(
      external_deps(&units).into_iter().collect::<Vec<_>>(),
      vec!["data.volume", "other.network", "shared.pod"]
    );
  }
}
