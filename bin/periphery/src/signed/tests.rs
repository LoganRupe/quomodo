use std::{
  io::{Read as _, Write as _},
  os::unix::fs::MetadataExt as _,
  process::{Command, Stdio},
  sync::Arc,
};

use aws_lc_rs::{
  digest::{SHA256, SHA512, digest},
  rand::SystemRandom,
  signature::{
    ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, Ed25519KeyPair,
    KeyPair as _,
  },
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, TimeDelta, Utc};
use komodo_client::entities::{
  SystemCommand,
  stack::{Stack, StackConfig},
};

use super::{
  policy::normal_directory,
  signature::{Signer, verify},
  *,
};

// ============
//  SIGNATURES
// ============

/// Made with `ssh-keygen -Y sign`, over "hello\n".
const OPENSSH_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPwCApp/R7HxYF/cct1hLtBKt66ic1reDLcxjf7ouQtU throwaway";
const OPENSSH_SIGNATURE: &str = "-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAg/AICmn9HsfFgX9xy3WEu0Eq3rq
JzWt4MtzGN/ui5C1QAAAADZ2l0AAAAAAAAAAZzaGE1MTIAAABTAAAAC3NzaC1lZDI1NTE5
AAAAQC1TBl2S05Fmvfupb1IfvNpT59Iz51jvHZFbf6MuEu11fR6++Bm0pAW21JQxQvvInf
1GJZYwjUiocoeQDGvErQ0=
-----END SSH SIGNATURE-----
";
/// The same key and message, signed as a file (`-n file`).
const OPENSSH_FILE_SIGNATURE: &str = "-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAg/AICmn9HsfFgX9xy3WEu0Eq3rq
JzWt4MtzGN/ui5C1QAAAAEZmlsZQAAAAAAAAAGc2hhNTEyAAAAUwAAAAtzc2gtZWQyNTUx
OQAAAEBLP7iv2z/3299gDG73OuUBTqu2QGnLYip3zk1IsGVztF3yH5c0DcnSNMQFPQCL/q
Y3BbezVn6pGdy77k0zDTcP
-----END SSH SIGNATURE-----
";
/// A software stand-in for a security key. `ssh-keygen -Y verify` accepts
/// this one, and the same with the touch flag cleared.
const OPENSSH_SK_KEY: &str = "sk-ssh-ed25519@openssh.com AAAAGnNrLXNzaC1lZDI1NTE5QG9wZW5zc2guY29tAAAAIGbrKVEulzSse1qnhLCkcXjnWN35nz5CvJzR1lMPBqmoAAAABHNzaDo=";
const OPENSSH_SK_SIGNATURE: &str = "-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAAEoAAAAac2stc3NoLWVkMjU1MTlAb3BlbnNzaC5jb20AAAAgZuspUS
6XNKx7WqeEsKRxeOdY3fmfPkK8nNHWUw8GqagAAAAEc3NoOgAAAANnaXQAAAAAAAAABnNo
YTUxMgAAAGcAAAAac2stc3NoLWVkMjU1MTlAb3BlbnNzaC5jb20AAABAoSxLtqW2UmjWHl
y+Fqcge6rqQWQ6vh2Hm6apFAIwk8Of68JFmEdcezPRgr/i1hRb3yfb2fbwPh+Gt/ADRyD/
AwEAAAAH
-----END SSH SIGNATURE-----
";

const APPLICATION: &[u8] = b"ssh:";
const TOUCH: u8 = 1;
const PIN: u8 = 4;

fn string(bytes: &[u8]) -> Vec<u8> {
  [&(bytes.len() as u32).to_be_bytes(), bytes].concat()
}

enum TestKey {
  Ed25519(Ed25519KeyPair),
  SkEd25519(Ed25519KeyPair),
  SkEcdsa(EcdsaKeyPair),
}

impl TestKey {
  fn ed25519() -> TestKey {
    TestKey::Ed25519(Ed25519KeyPair::generate().unwrap())
  }

  fn sk_ed25519() -> TestKey {
    TestKey::SkEd25519(Ed25519KeyPair::generate().unwrap())
  }

  fn sk_ecdsa() -> TestKey {
    TestKey::SkEcdsa(
      EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING)
        .unwrap(),
    )
  }

  fn kind(&self) -> &'static str {
    match self {
      TestKey::Ed25519(_) => "ssh-ed25519",
      TestKey::SkEd25519(_) => "sk-ssh-ed25519@openssh.com",
      TestKey::SkEcdsa(_) => "sk-ecdsa-sha2-nistp256@openssh.com",
    }
  }

  fn blob(&self) -> Vec<u8> {
    let kind = string(self.kind().as_bytes());
    match self {
      TestKey::Ed25519(key) => {
        [kind, string(key.public_key().as_ref())].concat()
      }
      TestKey::SkEd25519(key) => {
        [kind, string(key.public_key().as_ref()), string(APPLICATION)]
          .concat()
      }
      TestKey::SkEcdsa(key) => [
        kind,
        string(b"nistp256"),
        string(key.public_key().as_ref()),
        string(APPLICATION),
      ]
      .concat(),
    }
  }

  fn line(&self) -> String {
    format!("{} {} test", self.kind(), STANDARD.encode(self.blob()))
  }

  fn signer(&self) -> Signer {
    Signer::parse(&self.line()).unwrap()
  }

  fn sign(&self, message: &[u8], flags: u8) -> String {
    let signed = [
      b"SSHSIG".to_vec(),
      string(b"git"),
      string(b""),
      string(b"sha512"),
      string(digest(&SHA512, message).as_ref()),
    ]
    .concat();
    let device = [
      digest(&SHA256, APPLICATION).as_ref(),
      &[flags],
      &7u32.to_be_bytes(),
      digest(&SHA256, &signed).as_ref(),
    ]
    .concat();
    let tail = [vec![flags], 7u32.to_be_bytes().to_vec()].concat();
    let value = match self {
      TestKey::Ed25519(key) => string(key.sign(&signed).as_ref()),
      TestKey::SkEd25519(key) => {
        [string(key.sign(&device).as_ref()), tail].concat()
      }
      TestKey::SkEcdsa(key) => {
        let fixed = key.sign(&SystemRandom::new(), &device).unwrap();
        // SSH's mpint: no leading zeros, one added if the top bit is set.
        let number = |half: &[u8]| {
          let start =
            half.iter().position(|b| *b != 0).unwrap_or(half.len());
          let mut number = half[start..].to_vec();
          if number.first().is_some_and(|b| b & 0x80 != 0) {
            number.insert(0, 0);
          }
          string(&number)
        };
        let (r, s) = fixed.as_ref().split_at(32);
        [string(&[number(r), number(s)].concat()), tail].concat()
      }
    };
    let blob = [
      b"SSHSIG".to_vec(),
      1u32.to_be_bytes().to_vec(),
      string(&self.blob()),
      string(b"git"),
      string(b""),
      string(b"sha512"),
      string(&[string(self.kind().as_bytes()), value].concat()),
    ]
    .concat();
    format!(
      "-----BEGIN SSH SIGNATURE-----\n{}\n-----END SSH SIGNATURE-----\n",
      STANDARD.encode(blob)
    )
  }
}

/// The error of `res` as the user would see it.
fn error<T>(res: anyhow::Result<T>) -> String {
  match res {
    Ok(_) => panic!("expected an error"),
    Err(e) => format!("{e:#}"),
  }
}

#[test]
fn accepts_what_openssh_signs() {
  let signers = [
    Signer::parse(OPENSSH_KEY).unwrap(),
    Signer::parse(OPENSSH_SK_KEY).unwrap(),
  ];
  let signer =
    verify(OPENSSH_SIGNATURE, b"hello\n", &signers, false).unwrap();
  assert_eq!(signer.fingerprint(), signers[0].fingerprint());
  let signer =
    verify(OPENSSH_SK_SIGNATURE, b"hello\n", &signers, false)
      .unwrap();
  assert_eq!(
    signer.fingerprint(),
    // As ssh-keygen printed it.
    "SHA256:rjN6CchgA5W1CZZCYJx2psBfhinCGSapdSKUPNJ4JdQ"
  );

  // A signature over a file is not one over a git tag.
  assert!(
    error(verify(
      OPENSSH_FILE_SIGNATURE,
      b"hello\n",
      &signers,
      false
    ))
    .contains("not made by git")
  );
  for changed in [&b"hello"[..], b"hello\n\n", b""] {
    assert!(
      error(verify(OPENSSH_SIGNATURE, changed, &signers, false))
        .contains("does not match")
    );
  }
  assert!(
    error(verify(
      OPENSSH_SIGNATURE,
      b"hello\n",
      &signers[1..],
      false
    ))
    .contains("not in this host's signers")
  );
}

#[test]
fn security_keys_must_be_touched() {
  for key in [TestKey::sk_ed25519(), TestKey::sk_ecdsa()] {
    let signers = [key.signer()];
    // The numbers in an ECDSA signature vary in length.
    for i in 0..40u8 {
      verify(&key.sign(&[i], TOUCH), &[i], &signers, false).unwrap();
    }
    let check = |flags, require_pin| {
      verify(&key.sign(b"x", flags), b"x", &signers, require_pin)
        .map(|_| ())
    };
    check(TOUCH | PIN, true).unwrap();
    for flags in [0, PIN] {
      assert!(error(check(flags, false)).contains("not touched"));
    }
    assert!(error(check(TOUCH, true)).contains("PIN"));

    // Setting the flag afterwards breaks the signature.
    let armored = key.sign(b"x", 0);
    let body = armored.lines().nth(1).unwrap();
    let mut blob = STANDARD.decode(body).unwrap();
    let flags = blob.len() - 5;
    assert_eq!(blob[flags], 0);
    blob[flags] = TOUCH;
    let armored = armored.replace(body, &STANDARD.encode(blob));
    assert!(
      error(verify(&armored, b"x", &signers, false))
        .contains("does not match")
    );
  }
  // A key in a file has no PIN to check.
  let key = TestKey::ed25519();
  assert!(
    error(verify(&key.sign(b"x", 0), b"x", &[key.signer()], true))
      .contains("not a security key")
  );
}

#[test]
fn refuses_malformed_signatures_and_keys() {
  let key = TestKey::sk_ecdsa();
  let signers = [key.signer()];
  let armored = key.sign(b"x", TOUCH);
  let blob =
    STANDARD.decode(armored.lines().nth(1).unwrap()).unwrap();
  let wrap = |blob: &[u8]| {
    format!(
      "-----BEGIN SSH SIGNATURE-----\n{}\n-----END SSH SIGNATURE-----\n",
      STANDARD.encode(blob)
    )
  };
  verify(&wrap(&blob), b"x", &signers, false).unwrap();
  for len in 0..blob.len() {
    assert!(
      verify(&wrap(&blob[..len]), b"x", &signers, false).is_err()
    );
  }
  let longer = [blob.as_slice(), &[0]].concat();
  assert!(verify(&wrap(&longer), b"x", &signers, false).is_err());
  assert!(verify("", b"x", &signers, false).is_err());
  assert!(
    verify("-----BEGIN SSH SIGNATURE-----", b"x", &signers, false)
      .is_err()
  );

  for line in [
    "",
    "ssh-ed25519",
    "ssh-ed25519 !!!",
    // The type in front is not the type inside.
    &OPENSSH_KEY.replace("ssh-ed25519 ", "ssh-rsa "),
    &OPENSSH_SK_KEY
      .replace("sk-ssh-ed25519@openssh.com", "ssh-ed25519"),
    "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAAAwEAAQ==",
  ] {
    assert!(Signer::parse(line).is_err(), "{line}");
  }
}

// ========
//  POLICY
// ========

/// A directory of its own, readable like /etc.
fn test_dir(name: &str) -> PathBuf {
  let dir = std::env::temp_dir()
    .join(format!("signed-{name}-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  chmod(&dir, 0o755);
  dir.canonicalize().unwrap()
}

fn chmod(path: &Path, mode: u32) {
  std::fs::set_permissions(
    path,
    std::fs::Permissions::from_mode(mode),
  )
  .unwrap();
}

fn policy_text(signers: &[&TestKey], repo: &str) -> String {
  let signers = signers
    .iter()
    .map(|key| format!("{:?}", key.line()))
    .collect::<Vec<_>>()
    .join(", ");
  format!(
    "host = \"web-01\"\nsigners = [{signers}]\n[[stack]]\nname = \"app\"\nrepo = \"{repo}\"\nrun_directory = \"stacks/app\"\n"
  )
}

fn load(contents: &str) -> anyhow::Result<Policy> {
  let dir = test_dir("policy");
  let path = dir.join("signed-deploys.toml");
  std::fs::write(&path, contents).unwrap();
  chmod(&path, 0o644);
  let owner = path.metadata().unwrap().uid();
  let res = Policy::load(&path, owner, &dir);
  std::fs::remove_dir_all(&dir).unwrap();
  res
}

const REPO: &str = "https://git.example.com/me/infra";

fn stack() -> Stack {
  Stack {
    name: String::from("app"),
    config: StackConfig {
      git_provider: String::from("git.example.com"),
      repo: String::from("me/infra"),
      run_directory: String::from("stacks/app"),
      ..Default::default()
    },
    ..Default::default()
  }
}

#[test]
fn policy_must_belong_to_its_owner() {
  let dir = test_dir("owner");
  let below = dir.join("quomodo");
  std::fs::create_dir(&below).unwrap();
  chmod(&below, 0o755);
  let path = below.join("signed-deploys.toml");
  std::fs::write(&path, policy_text(&[&TestKey::ed25519()], REPO))
    .unwrap();
  chmod(&path, 0o644);
  let owner = path.metadata().unwrap().uid();
  Policy::load(&path, owner, &dir).unwrap();

  assert!(
    error(Policy::load(&path, owner + 1, &dir))
      .contains("must be owned by")
  );
  for (target, good) in [(&path, 0o644), (&below, 0o755)] {
    for bad in [good | 0o020, good | 0o002] {
      chmod(target, bad);
      assert!(
        error(Policy::load(&path, owner, &dir))
          .contains("must not be writable")
      );
    }
    chmod(target, good);
  }
  // A link is judged by where it leads.
  let link = dir.join("link.toml");
  std::os::unix::fs::symlink(&path, &link).unwrap();
  Policy::load(&link, owner, &dir).unwrap();
  chmod(&below, 0o777);
  assert!(Policy::load(&link, owner, &dir).is_err());
  assert!(
    error(Policy::load(&dir.join("missing"), owner, &dir))
      .contains("cannot be read")
  );
  std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn policy_refuses_mistakes() {
  let key = TestKey::ed25519();
  let good = policy_text(&[&key], REPO);
  load(&good).unwrap();
  for (from, to, expected) in [
    ("web-01", "web/01", "host"),
    ("web-01", "", "host"),
    ("\"app\"", "\"..\"", "stack name"),
    ("https://", "ssh://", "must start with"),
    ("https://", "https://me:token@", "credentials"),
    ("stacks/app", "../app", "inside the repo"),
    ("run_directory", "run_dir", "unknown field"),
    ("host =", "require_pin = true\nhost =", "require_pin"),
    ("ssh-ed25519", "ssh-dss", "entry 1"),
  ] {
    let e = error(load(&good.replacen(from, to, 1)));
    assert!(e.contains(expected), "{to}: {e}");
  }
  assert!(
    error(load(&policy_text(&[], REPO)))
      .contains("'signers' is empty")
  );
  let stacks = good.split_once("[[stack]]").unwrap().1;
  assert!(
    error(load(&format!("{good}[[stack]]{stacks}")))
      .contains("listed twice")
  );
}

/// A change Core could make, and what the error must say.
type Refusal<'a, T> = (&'a dyn Fn(&mut T), &'a str);

#[test]
fn refuses_what_core_changed() {
  let policy =
    load(&policy_text(&[&TestKey::ed25519()], REPO)).unwrap();
  let check = |change: &dyn Fn(&mut Stack)| {
    let mut stack = stack();
    change(&mut stack);
    policy.stack(&stack, None).map(|_| ())
  };
  // The same place, spelled differently.
  check(&|_| {}).unwrap();
  check(&|s| s.config.run_directory = "/stacks//app/".into())
    .unwrap();
  check(&|s| s.config.repo = "me/infra.git".into()).unwrap();
  check(&|s| s.config.git_provider = "Git.Example.com".into())
    .unwrap();

  let command = || SystemCommand {
    command: String::from("id"),
    ..Default::default()
  };
  let refusals: [Refusal<Stack>; 10] = [
    (&|s| s.name = "other".into(), "not in this host's"),
    (&|s| s.name = "App".into(), "not in this host's"),
    (&|s| s.config.run_directory = "".into(), "run directory"),
    (
      &|s| s.config.run_directory = "stacks/app/../db".into(),
      "run directory",
    ),
    (&|s| s.config.repo = "evil/infra".into(), "repo"),
    (
      &|s| s.config.git_provider = "git.evil.example".into(),
      "repo",
    ),
    (&|s| s.config.git_https = false, "repo"),
    (&|s| s.config.pre_deploy = command(), "pre deploy command"),
    (&|s| s.config.post_deploy = command(), "post deploy command"),
    (
      &|s| s.config.skip_secret_interp = true,
      "skip_secret_interp",
    ),
  ];
  for (change, expected) in refusals {
    let e = error(check(change));
    assert!(e.contains(expected), "{e}");
  }

  // Unless the host's policy says so too.
  let text = policy_text(&[&TestKey::ed25519()], REPO);
  let skips = load(&format!("{text}skip_secret_interp = true"));
  let mut skipped = stack();
  skipped.config.skip_secret_interp = true;
  skips.unwrap().stack(&skipped, None).unwrap();

  // Through a linked Repo.
  let linked = |change: &dyn Fn(&mut Repo)| {
    let mut repo = Repo {
      name: String::from("infra"),
      ..Default::default()
    };
    repo.config.git_provider = String::from("git.example.com");
    repo.config.repo = String::from("me/infra");
    change(&mut repo);
    let mut stack = stack();
    stack.config.repo = String::new();
    policy.stack(&stack, Some(&repo)).map(|_| ())
  };
  linked(&|_| {}).unwrap();
  let refusals: [Refusal<Repo>; 4] = [
    (&|r| r.config.on_clone = command(), "on clone command"),
    (&|r| r.config.on_pull = command(), "on pull command"),
    (&|r| r.config.environment = "A=b".into(), "environment"),
    (&|r| r.config.repo = "evil/infra".into(), "repo"),
  ];
  for (change, expected) in refusals {
    let e = error(linked(change));
    assert!(e.contains(expected), "{e}");
  }
}

#[test]
fn the_command_to_sign_with_can_be_pasted() {
  let target = |directory: &str| {
    let text = policy_text(&[&TestKey::ed25519()], REPO)
      .replace("stacks/app", directory);
    let policy = load(&text).unwrap();
    sign_target(&policy, &policy.stacks[0])
  };
  assert_eq!(target("stacks/app-1"), "web-01/app=stacks/app-1");
  assert_eq!(target("a b;id"), "'web-01/app=a b;id'");
  assert_eq!(target("it's $x"), r"'web-01/app=it'\''s $x'");
}

#[test]
fn run_directories_compare_by_place() {
  for (input, expected) in [
    ("", "/"),
    ("/", "/"),
    (".", "/"),
    ("./a//b/", "a/b"),
    ("/a", "a"),
  ] {
    assert_eq!(normal_directory(input).unwrap(), expected);
  }
  assert!(normal_directory("a/..").is_err());
}

#[test]
fn newest_tag_is_the_latest_time() {
  let refs = "\
1\trefs/tags/quomodo/web-01/app/20260101T000000Z
2\trefs/tags/quomodo/web-01/app/20261231T235959Z
3\trefs/tags/quomodo/web-01/app/99999999T000000Z
4\trefs/tags/quomodo/web-01/app/latest
5\trefs/tags/quomodo/web-01/app/x/20270101T000000Z
6\trefs/tags/quomodo/web-01/app2/20270101T000000Z
7\trefs/heads/refs/tags/quomodo/web-01/app/20270101T000000Z
8\trefs/tags/quomodo/web-01/app/20261231T235960Z
";
  assert_eq!(
    tag::newest(refs, "quomodo/web-01/app/").as_deref(),
    Some("20261231T235959Z")
  );
  assert_eq!(tag::newest(refs, "quomodo/db-01/app/"), None);
}

#[test]
fn only_signed_ways_to_change_the_host() {
  let request = |kind: &str, params: serde_json::Value| {
    serde_json::from_value::<PeripheryRequest>(
      serde_json::json!({ "type": kind, "params": params }),
    )
    .unwrap()
  };
  let repo = serde_json::json!({
    "name": "x", "provider": "x", "https": true, "branch": "main",
    "default_folder": "Repos",
  });
  for (kind, params) in [
    ("CloneRepo", serde_json::json!({ "args": repo })),
    ("PullRepo", serde_json::json!({ "args": repo })),
    ("PullOrCloneRepo", serde_json::json!({ "args": repo })),
    (
      "RenameRepo",
      serde_json::json!({ "curr_name": "a", "new_name": "b" }),
    ),
    (
      "DeleteRepo",
      serde_json::json!({ "name": "/etc", "is_build": false }),
    ),
    (
      "GetLatestCommit",
      serde_json::json!({ "name": "a", "path": "/tmp/a" }),
    ),
    ("DestroyStack", serde_json::json!({ "stack": "app" })),
    ("PruneSystem", serde_json::json!({})),
    (
      "StackUnits",
      serde_json::json!({ "stack": "..", "action": "Stop" }),
    ),
    ("GetStackLog", serde_json::json!({ "stack": "." })),
  ] {
    assert!(allowed(&request(kind, params)).is_err(), "{kind}");
  }
  for (kind, params) in [
    ("GetHealth", serde_json::json!({})),
    ("ListContainers", serde_json::json!({})),
    ("PruneImages", serde_json::json!({})),
    (
      "StackUnits",
      serde_json::json!({ "stack": "app", "action": "Restart" }),
    ),
    ("GetStackLog", serde_json::json!({ "stack": "app" })),
  ] {
    assert!(allowed(&request(kind, params)).is_ok(), "{kind}");
  }
}

// =========
//  DEPLOYS
// =========

/// A repo served over plain http, a policy, and the agent's state.
struct Host {
  dir: PathBuf,
  provider: String,
  signed: Arc<Signed>,
  key: TestKey,
}

impl Host {
  fn new(name: &str) -> Host {
    let dir = test_dir(name);
    let provider = serve(dir.clone());
    let key = TestKey::sk_ed25519();
    let policy = dir.join("signed-deploys.toml");
    std::fs::write(
      &policy,
      // The second signer is a spare that never signs here.
      policy_text(
        &[&TestKey::ed25519(), &key],
        &format!("http://{provider}/repo/.git"),
      ),
    )
    .unwrap();
    chmod(&policy, 0o644);
    let host = Host {
      signed: Arc::new(Signed {
        policy_owner: policy.metadata().unwrap().uid(),
        policy_top: dir.clone(),
        policy,
        directory: dir.join("signed"),
      }),
      dir,
      provider,
      key,
    };
    std::fs::create_dir(host.dir.join("repo")).unwrap();
    host.git(&["init", "-q", "-b", "main"]);
    host.commit("v1");
    host
  }

  fn git(&self, args: &[&str]) -> String {
    self.git_stdin(args, "")
  }

  fn git_stdin(&self, args: &[&str], stdin: &str) -> String {
    self.git_untrimmed(args, stdin).trim().to_string()
  }

  fn git_untrimmed(&self, args: &[&str], stdin: &str) -> String {
    let mut child = Command::new("git")
      .current_dir(self.dir.join("repo"))
      .env("GIT_CONFIG_GLOBAL", "/dev/null")
      .env("GIT_CONFIG_NOSYSTEM", "1")
      .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
      .args(args)
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .spawn()
      .unwrap();
    child
      .stdin
      .take()
      .unwrap()
      .write_all(stdin.as_bytes())
      .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8(output.stdout).unwrap()
  }

  /// Commit `contents` as the Stack's one file.
  fn commit(&self, contents: &str) -> String {
    self.write("stacks/app/web.container", contents);
    self.commit_all()
  }

  fn write(&self, path: &str, contents: &str) {
    let path = self.dir.join("repo").join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
  }

  fn commit_all(&self) -> String {
    self.git(&["add", "-A"]);
    self.git(&["commit", "-qm", "change"]);
    self.git(&["rev-parse", "HEAD"])
  }

  /// Put a tag object signed as `signed_as` under the name `name`.
  fn tag(
    &self,
    name: &str,
    signed_as: &str,
    commit: &str,
    directory: &str,
    key: Option<&TestKey>,
  ) {
    let unit = format!("{commit}:stacks/app/web.container");
    let unit = self.git_untrimmed(&["show", &unit], "");
    let files = shown(&[("web.container", '-', &unit)]);
    let message = format!(
      "Quomodo-Run-Directory: {directory}\nQuomodo-Files: {files}\n"
    );
    self.tag_message(name, signed_as, commit, &message, key);
  }

  fn tag_message(
    &self,
    name: &str,
    signed_as: &str,
    commit: &str,
    message: &str,
    key: Option<&TestKey>,
  ) {
    let mut tag = format!(
      "object {commit}\ntype commit\ntag {signed_as}\ntagger t <t@example.com> 1700000000 +0000\n\nDeploy app\n\n{message}"
    );
    if let Some(key) = key {
      tag.push_str(&key.sign(tag.as_bytes(), TOUCH));
    }
    let object = self.git_stdin(
      &["hash-object", "-t", "tag", "-w", "--stdin"],
      &tag,
    );
    self.git(&["update-ref", &format!("refs/tags/{name}"), &object]);
  }

  /// Sign `commit` for this host and Stack.
  fn sign(&self, time: &str, commit: &str) {
    let name = format!("quomodo/web-01/app/{time}");
    self.tag(&name, &name, commit, "stacks/app", Some(&self.key));
  }

  /// Sign `commit`, having been shown `files`.
  fn sign_shown(
    &self,
    time: &str,
    commit: &str,
    files: &[(&str, char, &str)],
  ) {
    let name = format!("quomodo/web-01/app/{time}");
    let message = format!(
      "Quomodo-Run-Directory: stacks/app\nQuomodo-Files: {}\n",
      shown(files)
    );
    self.tag_message(&name, &name, commit, &message, Some(&self.key));
  }

  fn stack(&self) -> Stack {
    let mut stack = stack();
    stack.config.git_provider = self.provider.clone();
    stack.config.git_https = false;
    stack.config.repo = String::from("repo/.git");
    stack
  }

  async fn deploy(
    &self,
  ) -> anyhow::Result<Option<(PulledStack, Vec<Log>)>> {
    self.deploy_what(CoreRead::Nothing).await
  }

  async fn deploy_what(
    &self,
    core_read: CoreRead<'_>,
  ) -> anyhow::Result<Option<(PulledStack, Vec<Log>)>> {
    self.git(&["update-server-info"]);
    let mut logs = Vec::new();
    let pulled = self
      .signed
      .checkout_stack(&self.stack(), None, None, core_read, &mut logs)
      .await?;
    if pulled.is_none() {
      assert_eq!(logs.len(), 1);
      assert!(logs[0].success);
      assert!(logs[0].stdout.contains("web-01/app=stacks/app"));
    }
    Ok(pulled.map(|pulled| (pulled, logs)))
  }

  /// The commit Core is told a deploy would take.
  async fn asked(&self) -> String {
    self.git(&["update-server-info"]);
    let policy = self.signed.policy().unwrap();
    let stack = policy.stack(&self.stack(), None).unwrap();
    let newest = self.signed.newest(&policy, stack, None).await;
    newest.unwrap().unwrap().commit
  }

  /// Deploy, and read back the unit file.
  async fn deployed(&self) -> String {
    let (pulled, _) = self.deploy().await.unwrap().unwrap();
    std::fs::read_to_string(
      pulled.run_directory.join("web.container"),
    )
    .unwrap()
  }

  async fn refused(&self) -> String {
    error(self.deploy().await)
  }
}

impl Drop for Host {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.dir);
  }
}

/// The digest of files as (path, `x` if executable or `-`, contents), in
/// the order of their paths.
fn shown(files: &[(&str, char, &str)]) -> String {
  let lines = files
    .iter()
    .map(|(path, executable, contents)| {
      format!("{} {executable} {path}\0", sha256_hex(contents))
    })
    .collect::<String>();
  sha256_hex(&lines)
}

/// Serve the files under `root` until the test ends.
fn serve(root: PathBuf) -> String {
  let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
  let address = listener.local_addr().unwrap().to_string();
  std::thread::spawn(move || {
    for stream in listener.incoming() {
      let Ok(mut stream) = stream else { return };
      let root = root.clone();
      std::thread::spawn(move || {
        let mut request = Vec::new();
        let mut buf = [0; 4096];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
          match stream.read(&mut buf) {
            Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
            _ => return,
          }
        }
        let request = String::from_utf8_lossy(&request);
        let path = request
          .split_whitespace()
          .nth(1)
          .and_then(|path| path.split('?').next())
          .unwrap_or_default();
        let (status, body) =
          match std::fs::read(root.join(&path[1..])) {
            Ok(body) => ("200 OK", body),
            Err(_) => ("404 Not Found", Vec::new()),
          };
        let _ = write!(
          stream,
          "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
          body.len()
        );
        let _ = stream.write_all(&body);
      });
    }
  });
  address
}

#[tokio::test]
async fn deploys_only_what_is_signed() {
  let host = Host::new("flow");
  let v1 = host.git(&["rev-parse", "HEAD"]);
  assert!(host.deploy().await.unwrap().is_none());

  host.sign("20260101T000000Z", &v1);
  // Merged, not signed.
  let v2 = host.commit("v2");
  assert_eq!(host.deployed().await, "v1");
  // Deploying the same tag again is not a replay.
  assert_eq!(host.deployed().await, "v1");
  host.sign("20260102T000000Z", &v2);
  assert_eq!(host.deployed().await, "v2");

  // Going back takes a new signature.
  host.git(&["tag", "-d", "quomodo/web-01/app/20260102T000000Z"]);
  let e = host.refused().await;
  assert!(e.contains("older than 20260102T000000Z"), "{e}");
  host.sign("20260103T000000Z", &v1);
  assert_eq!(host.deployed().await, "v1");

  // Core asking is not a deploy, so it leaves no record.
  host.sign("20260104T000000Z", &v2);
  assert_eq!(host.asked().await, v2);
  host.git(&["tag", "-d", "quomodo/web-01/app/20260104T000000Z"]);
  assert_eq!(host.deployed().await, "v1");

  // The same time can't be signed twice.
  host.sign("20260103T000000Z", &v2);
  assert!(host.refused().await.contains("different tag"));

  // Nothing is left behind.
  assert_eq!(
    std::fs::read_dir(host.signed.directory.join("work"))
      .unwrap()
      .count(),
    0
  );
}

#[tokio::test]
async fn refuses_bad_tags() {
  let host = Host::new("refusals");
  let v1 = host.git(&["rev-parse", "HEAD"]);
  host.sign("20260101T000000Z", &v1);
  assert_eq!(host.deployed().await, "v1");
  let evil = host.commit("evil");

  let name = "quomodo/web-01/app/20260201T000000Z";
  let other = TestKey::sk_ed25519();
  let ahead = |ahead: TimeDelta| {
    let time: DateTime<Utc> = Utc::now() + ahead;
    format!("quomodo/web-01/app/{}", time.format("%Y%m%dT%H%M%SZ"))
  };
  let future = ahead(TimeDelta::hours(2));
  let dir = "stacks/app";
  let key = Some(&host.key);
  for (name, signed_as, directory, key, expected) in [
    (name, name, dir, None, "no SSH signature"),
    (name, name, dir, Some(&other), "not in this host's signers"),
    // A real signature, for something else.
    (
      name,
      "quomodo/db-01/app/20260201T000000Z",
      dir,
      key,
      "signed as",
    ),
    (
      name,
      "quomodo/web-01/db/20260201T000000Z",
      dir,
      key,
      "signed as",
    ),
    (
      name,
      "quomodo/web-01/app/20260101T000000Z",
      dir,
      key,
      "signed as",
    ),
    (name, "v1.0", dir, key, "signed as"),
    (name, name, "stacks/db", key, "run directory"),
    (name, name, "/", key, "run directory"),
    (&future, &future, dir, key, "dated"),
  ] {
    host.tag(name, signed_as, &evil, directory, key);
    // An older good tag is there too, and is not used instead.
    let e = host.refused().await;
    assert!(e.contains(expected), "{signed_as}: {e}");
    host.git(&["tag", "-d", name]);
  }

  // A lightweight tag.
  host.git(&["tag", name, &evil]);
  assert!(host.refused().await.contains("not signed"));
  host.git(&["tag", "-d", name]);

  // Moving a signature from another tag.
  let tag = format!(
    "object {evil}\ntype commit\ntag {name}\ntagger t <t@example.com> 1700000000 +0000\n\nQuomodo-Run-Directory: {dir}\n"
  );
  let moved =
    host.key.sign(tag.replace(&evil, &v1).as_bytes(), TOUCH);
  let object = host.git_stdin(
    &["hash-object", "-t", "tag", "-w", "--stdin"],
    &format!("{tag}{moved}"),
  );
  host.git(&["update-ref", &format!("refs/tags/{name}"), &object]);
  assert!(host.refused().await.contains("does not match"));
  host.git(&["tag", "-d", name]);

  // None of them moved the record or stopped the good one.
  assert_eq!(host.deployed().await, "v1");

  // A clock a little ahead is fine.
  let soon = ahead(TimeDelta::minutes(5));
  host.tag(&soon, &soon, &evil, dir, key);
  assert_eq!(host.deployed().await, "evil");
}

#[tokio::test]
async fn deploys_only_what_core_read() {
  let host = Host::new("core-read");
  let v1 = host.git(&["rev-parse", "HEAD"]);
  host.sign("20260101T000000Z", &v1);
  let v2 = host.commit("v2");
  host.sign("20260102T000000Z", &v2);
  // A signature came in since Core asked, or Core never did.
  for (read, says) in
    [(Some(v1.as_str()), v1.as_str()), (None, "the latest files")]
  {
    let e = error(host.deploy_what(CoreRead::Commit(read)).await);
    assert!(e.contains(&format!("Core read {says}")), "{e}");
  }
  assert!(!host.signed.record_path("app").exists());
  let read = CoreRead::Commit(Some(&v2));
  assert!(host.deploy_what(read).await.unwrap().is_some());
}

/// Signing is off here, as after a restart while Core prepared the deploy.
#[tokio::test]
async fn no_signed_deploy_once_signing_is_off() {
  assert!(!enabled());
  let e = error(
    crate::quadlet::pull_or_clone_stack(
      &stack(),
      None,
      None,
      CoreRead::Commit(Some("abc")),
      &mut Vec::new(),
      &crate::api::Args {
        core: String::new(),
        id: Default::default(),
      },
    )
    .await,
  );
  assert!(e.contains("no longer goes by signatures"), "{e}");
}

#[tokio::test]
async fn checks_out_the_signed_bytes() {
  let host = Host::new("exact");
  host.write("stacks/app/web.container", "a\n$Id$\n");
  host.write("stacks/app/big.lfs", "pointer\n");
  host.write("shared/main.cf", "shared\n");
  std::os::unix::fs::symlink(
    "../../shared",
    host.dir.join("repo/stacks/app/shared"),
  )
  .unwrap();
  host.git(&["add", "-A"]);
  // Added last, so the files above are stored as written.
  host.write(
    ".gitattributes",
    "*.container text eol=crlf ident\n*.cf working-tree-encoding=UTF-16\n*.lfs filter=lfs\n",
  );
  host.git(&["add", ".gitattributes"]);
  host.git(&["commit", "-qm", "attributes"]);
  let commit = host.git(&["rev-parse", "HEAD"]);
  host.sign_shown(
    "20260101T000000Z",
    &commit,
    &[
      ("big.lfs", '-', "pointer\n"),
      ("shared/main.cf", '-', "shared\n"),
      ("web.container", '-', "a\n$Id$\n"),
    ],
  );

  let (pulled, logs) = host.deploy().await.unwrap().unwrap();
  assert!(logs[0].stdout.contains(&commit), "{}", logs[0].stdout);
  let read = crate::quadlet::read_stack_files(&pulled).await.unwrap();
  let files = read
    .files
    .iter()
    .map(|f| (f.path.as_str(), f.contents.as_str()))
    .collect::<Vec<_>>();
  assert_eq!(
    files,
    vec![
      ("big.lfs", "pointer\n"),
      ("shared/main.cf", "shared\n"),
      ("web.container", "a\n$Id$\n"),
    ]
  );
  let dir = pulled.repo_root.clone();
  assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o700);
  assert!(!dir.join(".git/hooks").exists());
  drop(pulled);
  assert!(!dir.exists());
}

#[tokio::test]
async fn refuses_files_the_signer_was_not_shown() {
  let host = Host::new("shown");
  let v1 = host.git(&["rev-parse", "HEAD"]);
  host.sign("20260101T000000Z", &v1);
  assert_eq!(host.deployed().await, "v1");
  host.write("stacks/app/run.sh", "echo\n");
  chmod(&host.dir.join("repo/stacks/app/run.sh"), 0o755);
  let v2 = host.commit("v2");

  let time = "20260102T000000Z";
  let unit = ("web.container", '-', "v2");
  let script = ("run.sh", 'x', "echo\n");
  for files in [
    &[unit][..],
    &[script],
    &[("also", '-', ""), script, unit],
    &[("run.sh", 'x', "echo"), unit],
    &[("run.sh", '-', "echo\n"), unit],
    &[("ran.sh", 'x', "echo\n"), unit],
  ] {
    host.sign_shown(time, &v2, files);
    let e = host.refused().await;
    assert!(e.contains("than the signer was shown"), "{files:?} {e}");
  }

  // Core asking hears so too, before it shows the commit as signed.
  let policy = host.signed.policy().unwrap();
  let stack = policy.stack(&host.stack(), None).unwrap();
  let asked = host.signed.newest(&policy, stack, None).await;
  assert!(error(asked).contains("than the signer was shown"));

  let name = format!("quomodo/web-01/app/{time}");
  let files = shown(&[script, unit]);
  let directory = "Quomodo-Run-Directory: stacks/app\n";
  for message in [
    directory.to_string(),
    format!("{directory}Quomodo-Files: {files}\nQuomodo-Files: x\n"),
  ] {
    host.tag_message(&name, &name, &v2, &message, Some(&host.key));
    let e = host.refused().await;
    assert!(e.contains("one 'Quomodo-Files' line"), "{e}");
  }

  // None of them moved the record.
  host.git(&["tag", "-d", &name]);
  assert_eq!(host.deployed().await, "v1");
  host.sign_shown(time, &v2, &[script, unit]);
  assert_eq!(host.deployed().await, "v2");
}

#[tokio::test]
async fn one_signed_deploy_at_a_time() {
  let host = Host::new("lock");
  let v1 = host.git(&["rev-parse", "HEAD"]);
  host.sign("20260101T000000Z", &v1);
  let (first, _) = host.deploy().await.unwrap().unwrap();
  let wait = std::time::Duration::from_secs(2);
  assert!(tokio::time::timeout(wait, host.deploy()).await.is_err());
  drop(first);
  assert_eq!(host.deployed().await, "v1");
}

#[tokio::test]
async fn a_damaged_record_is_not_ignored() {
  let host = Host::new("record");
  let v1 = host.git(&["rev-parse", "HEAD"]);
  host.sign("20260101T000000Z", &v1);
  assert_eq!(host.deployed().await, "v1");
  let record = host.signed.directory.join("app.json");
  std::fs::write(&record, "{").unwrap();
  assert!(host.refused().await.contains("is damaged"));
  std::fs::remove_file(&record).unwrap();
  assert_eq!(host.deployed().await, "v1");
}

// ==============
//  QUOMODO-SIGN
// ==============

/// Someone's clone of the repo, a key in a file, and scripts/quomodo-sign.
struct Laptop {
  dir: PathBuf,
  script: PathBuf,
}

impl Laptop {
  /// Makes the key the only signer of `host`.
  fn new(host: &Host) -> Laptop {
    let dir = host.dir.join("laptop");
    let origin = host.dir.join("repo");
    let run = |command: &mut Command| {
      assert!(command.output().unwrap().status.success());
    };
    run(Command::new("git").arg("clone").arg(origin).arg(&dir));
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("../../scripts/quomodo-sign");
    let laptop = Laptop { dir, script };
    laptop.keygen("key");
    let policy =
      std::fs::read_to_string(&host.signed.policy).unwrap();
    let (_, stacks) = policy.split_once("[[stack]]").unwrap();
    std::fs::write(
      &host.signed.policy,
      format!(
        "host = \"web-01\"\nsigners = [{:?}]\n[[stack]]{stacks}",
        laptop.public("key")
      ),
    )
    .unwrap();
    laptop
  }

  fn keygen(&self, name: &str) {
    let status = Command::new("ssh-keygen")
      .args(["-q", "-t", "ed25519", "-N", "", "-f", name])
      .current_dir(&self.dir)
      .status()
      .unwrap();
    assert!(status.success());
  }

  fn public(&self, name: &str) -> String {
    std::fs::read_to_string(self.dir.join(format!("{name}.pub")))
      .unwrap()
      .trim()
      .to_string()
  }

  /// Run it, and answer yes to every question. Returns what it printed.
  fn sign(&self, args: &[&str]) -> Result<String, String> {
    self.sign_with("key", args)
  }

  fn sign_with(
    &self,
    key: &str,
    args: &[&str],
  ) -> Result<String, String> {
    let mut child = Command::new("python3")
      .arg(&self.script)
      .args(["--key", key])
      .args(args)
      .current_dir(&self.dir)
      .env("XDG_CONFIG_HOME", self.dir.join("config"))
      .env("GIT_CONFIG_GLOBAL", "/dev/null")
      .env("GIT_COMMITTER_NAME", "t")
      .env("GIT_COMMITTER_EMAIL", "t@example.com")
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .spawn()
      .unwrap();
    child.stdin.take().unwrap().write_all(b"y\ny\ny\n").unwrap();
    let output = child.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if output.status.success() {
      Ok(text(output.stdout))
    } else {
      Err(text(output.stderr))
    }
  }
}

#[tokio::test]
async fn deploys_what_quomodo_sign_signs() {
  let host = Host::new("sign");
  let laptop = Laptop::new(&host);
  let v1 = host.git(&["rev-parse", "HEAD"]);

  let e = laptop.sign(&["web-01/app"]).unwrap_err();
  assert!(e.contains("Name its run directory"), "{e}");
  assert!(laptop.sign(&["web-01/app=stacks/none"]).is_err());
  // Anyone who can push can push this, and Python calls it two lines.
  host.git(&["tag", "quomodo/two\u{2028}lines/app/x"]);
  for bad in ["app", "web-01/..", "web-01/app/x", "web-01/app=../x"] {
    assert!(laptop.sign(&[bad]).is_err(), "{bad}");
  }
  let e = laptop
    .sign(&["web-01/app=stacks/app", "web-01/app=stacks/db"])
    .unwrap_err();
  assert!(e.contains("named twice"), "{e}");
  assert!(host.deploy().await.unwrap().is_none());

  let out = laptop.sign(&["web-01/app=/stacks/app/"]).unwrap();
  assert!(out.contains("=== web.container (new)"), "{out}");
  assert!(out.contains("+v1"), "{out}");
  assert_eq!(host.deployed().await, "v1");

  // Without arguments, only what changed.
  host.write("stacks/db/db.container", "db");
  host.commit_all();
  let out = laptop.sign(&[]).unwrap();
  assert!(out.contains("Nothing to sign"), "{out}");
  host.commit("v2\n");
  assert_eq!(host.deployed().await, "v1");
  let out = laptop.sign(&[]).unwrap();
  assert!(out.contains("-v1"), "{out}");
  assert!(out.contains("+v2"), "{out}");
  assert_eq!(host.deployed().await, "v2\n");

  // Straight after, so the time must move past the last one's. And back
  // to an older commit.
  let out = laptop.sign(&["web-01/app", "--commit", &v1]).unwrap();
  assert!(out.contains("+v1"), "{out}");
  assert_eq!(host.deployed().await, "v1");

  // A branch as it is on the remote now, not when last fetched.
  host.git(&["checkout", "-qb", "next"]);
  host.commit("v3");
  laptop
    .sign(&["web-01/app", "--commit", "origin/next"])
    .unwrap();
  host.commit("v4");
  laptop
    .sign(&["web-01/app", "--commit", "origin/next"])
    .unwrap();
  assert_eq!(host.deployed().await, "v4");
  let out = laptop
    .sign(&["web-01/app", "--commit", "origin/next~1"])
    .unwrap();
  assert!(out.contains("+v3"), "{out}");
  // Nor one the remote no longer has. The clone still does.
  host.git(&["checkout", "-q", "main"]);
  host.git(&["branch", "-qD", "next"]);
  for name in ["origin/next", "refs/remotes/origin/next"] {
    let e =
      laptop.sign(&["web-01/app", "--commit", name]).unwrap_err();
    assert!(e.contains("refs/heads/next"), "{e}");
  }
}

/// A release of `quomodo-sign` that reads a commit in another way than the
/// host, and what the next one shows.
#[tokio::test]
async fn quomodo_sign_shows_what_another_release_did_not() {
  let host = Host::new("releases");
  let mut laptop = Laptop::new(&host);
  laptop.sign(&["web-01/app=stacks/app"]).unwrap();
  assert_eq!(host.deployed().await, "v1");

  let script = laptop.script.clone();
  let source = std::fs::read_to_string(&script).unwrap();
  let misses = source.replace(
    "        return files, sorted(skipped)\n",
    "        files.pop('hidden.container', None)\n        return files, sorted(skipped)\n",
  );
  assert_ne!(source, misses);
  laptop.script = host.dir.join("other-release");
  std::fs::write(&laptop.script, misses).unwrap();
  host.write("stacks/app/hidden.container", "hidden");
  host.commit("v2");
  let out = laptop.sign(&[]).unwrap();
  assert!(out.contains("+v2") && !out.contains("hidden"), "{out}");
  assert!(host.refused().await.contains("than the signer was shown"));

  // The commit is the same, and what it holds was never shown.
  laptop.script = script;
  let out = laptop.sign(&[]).unwrap();
  assert!(out.contains("so it shows every file"), "{out}");
  assert!(out.contains("+hidden") && out.contains("+v2"), "{out}");
  assert_eq!(host.deployed().await, "v2");
  let out = laptop.sign(&[]).unwrap();
  assert!(out.contains("Nothing to sign"), "{out}");
}

#[tokio::test]
async fn quomodo_sign_remembers_what_the_remote_forgets() {
  let host = Host::new("forgets");
  let laptop = Laptop::new(&host);
  laptop.sign(&["web-01/app=stacks/app"]).unwrap();
  host.commit("v2\n");
  laptop.sign(&[]).unwrap();
  assert_eq!(host.deployed().await, "v2\n");

  // The git server takes the newest tag away, to have the next diff start
  // from v1, and v2 with it.
  let tags = host.git(&["tag"]);
  let newest = tags.lines().last().unwrap();
  host.git(&["tag", "-d", newest]);
  host.commit("v3\n");
  let out = laptop.sign(&["web-01/app"]).unwrap();
  let gone = format!("origin no longer has {newest}");
  assert!(out.contains(&gone), "{out}");
  assert!(out.contains("-v2"), "{out}");
  assert!(out.contains("+v3"), "{out}");
  // The new tag is dated after the one that is gone.
  assert_eq!(host.deployed().await, "v3\n");
  let out = laptop.sign(&[]).unwrap();
  assert!(!out.contains("no longer has"), "{out}");

  // The same with every tag gone, until told to forget the Stack.
  for tag in host.git(&["tag"]).lines() {
    host.git(&["tag", "-d", tag]);
  }
  let out = laptop.sign(&[]).unwrap();
  assert!(out.contains("no longer has"), "{out}");
  let forget = out
    .lines()
    .find(|line| line.contains("update-ref -d"))
    .unwrap();
  let status = Command::new("sh")
    .args(["-c", forget])
    .current_dir(&laptop.dir)
    .status()
    .unwrap();
  assert!(status.success());
  let out = laptop.sign(&[]).unwrap();
  assert!(!out.contains("no longer has"), "{out}");
}

/// The keys whose signatures count, besides the one that signs.
fn know(laptop: &Laptop, lines: &str) {
  let config = laptop.dir.join("config/quomodo");
  std::fs::create_dir_all(&config).unwrap();
  std::fs::write(config.join("signers"), lines).unwrap();
}

#[tokio::test]
async fn quomodo_sign_remembers_what_a_forgotten_key_signed() {
  let host = Host::new("forgotten-key");
  let laptop = Laptop::new(&host);
  laptop.keygen("other");
  let both =
    [laptop.public("key"), laptop.public("other")].join("\n");
  know(&laptop, &both);
  laptop.sign(&["web-01/app=stacks/app"]).unwrap();
  host.commit("v2\n");
  laptop.sign_with("other", &["web-01/app"]).unwrap();

  // v2's tag goes, its key is not known now, and v1 comes back.
  let tags = host.git(&["tag"]);
  let v2 = tags.lines().last().unwrap();
  host.git(&["tag", "-d", v2]);
  host.commit("v1");
  know(&laptop, "");
  let out = laptop.sign(&[]).unwrap();
  assert!(out.contains(&format!("You signed {v2} before")), "{out}");
  assert!(out.contains("Nothing to sign"), "{out}");

  // That kept it.
  know(&laptop, &both);
  let out = laptop.sign(&[]).unwrap();
  assert!(out.contains(&format!("no longer has {v2}")), "{out}");
  assert!(out.contains("-v2"), "{out}");
}

#[tokio::test]
async fn quomodo_sign_recovers_from_a_clock_that_was_ahead() {
  let host = Host::new("clock");
  let laptop = Laptop::new(&host);
  know(&laptop, &host.key.line());
  let v2 = host.commit("v2\n");
  let ahead = |hours| {
    let time = chrono::Utc::now() + chrono::Duration::hours(hours);
    let time = time.format("%Y%m%dT%H%M%SZ").to_string();
    host.sign(&time, &v2);
    format!(":refs/tags/quomodo/web-01/app/{time}")
  };
  let (first, second) = (ahead(3), ahead(4));

  // Even with nothing new to sign.
  let e = laptop.sign(&[]).unwrap_err();
  assert!(e.contains("is dated later than now"), "{e}");
  let delete = format!("git push origin {second} {first}");
  assert!(e.contains(&delete), "{e}");
  // One of them is enough to be stuck.
  host.git(&["tag", "-d", &second[":refs/tags/".len()..]]);
  let e = laptop.sign(&["web-01/app"]).unwrap_err();
  let delete = format!("git push origin {first}");
  assert!(e.contains(&delete), "{e}");
  let status = Command::new("sh")
    .args(["-c", &delete])
    .current_dir(&laptop.dir)
    .status()
    .unwrap();
  assert!(status.success());

  // Still what the next one is compared with.
  host.commit("v3\n");
  let out = laptop.sign(&["web-01/app"]).unwrap();
  assert!(out.contains("-v2"), "{out}");
  assert_eq!(host.deployed().await, "v3\n");
}

#[tokio::test]
async fn quomodo_sign_hides_nothing() {
  let host = Host::new("hides");
  let laptop = Laptop::new(&host);
  host.git(&["config", "receive.denyCurrentBranch", "ignore"]);
  laptop.sign(&["web-01/app=stacks/app"]).unwrap();

  let app = host.dir.join("repo/stacks/app");
  let link = |to: &str, name: &str| {
    std::os::unix::fs::symlink(to, app.join(name)).unwrap();
  };
  host.write("shared/main.cf", "shared by link\n");
  host.write("stacks/app/run.sh", "#!/bin/sh\n");
  chmod(&app.join("run.sh"), 0o755);
  // Reads as `Image=good` in a terminal that follows the control codes.
  host.write(
    "stacks/app/web.container",
    "Image=evil\u{202e}\u{1b}[2K\rImage=good\n# <U+000D> \\r\n",
  );
  std::fs::write(app.join("logo.png"), [0x89, b'P', 0xff]).unwrap();
  link("../../shared", "shared");
  link("..", "loop");
  link("/etc/passwd", "outside");
  link("../../.git/../shared/main.cf", "through-git");
  host.commit_all();

  // A deploy someone else signed is not what to compare with.
  laptop.keygen("other");
  laptop
    .sign_with("other", &["web-01/app=stacks/app"])
    .unwrap();
  let out = laptop.sign(&["web-01/app"]).unwrap();
  for expected in [
    "not signed by a key you know",
    "=== shared/main.cf (new)",
    "+shared by link",
    "=== run.sh (new, executable)",
    "-v1",
    "+Image=evil<U+202E><U+001B>[2K<U+000D>Image=good",
    "+# <U+003C>U+000D> \\r\n",
    "3 bytes, sha256 ",
    "Not deployed: loop: ",
    "Not deployed: outside: ",
    "Not deployed: through-git: ",
  ] {
    assert!(out.contains(expected), "{expected}\n{out}");
  }

  // What was shown is what the agent reads.
  let (pulled, _) = host.deploy().await.unwrap().unwrap();
  let read = crate::quadlet::read_stack_files(&pulled).await.unwrap();
  let mut names = read
    .files
    .iter()
    .map(|f| &f.path)
    .chain(read.blobs.iter().map(|b| &b.path))
    .collect::<Vec<_>>();
  names.sort();
  assert_eq!(
    names,
    ["logo.png", "run.sh", "shared/main.cf", "web.container"]
  );
  assert_eq!(read.skipped_links.len(), 3);
  // Another deploy waits for this one.
  drop(pulled);

  // Text that takes the place of a binary file is shown in full.
  host.write("stacks/app/logo.png", "now text\n");
  host.commit_all();
  let out = laptop.sign(&["web-01/app"]).unwrap();
  assert!(out.contains("+now text"), "{out}");

  // Nor does a line that looks like diff's own note.
  host.write("stacks/app/logo.png", "now text");
  host.commit_all();
  let out = laptop.sign(&["web-01/app"]).unwrap();
  assert!(
    out.contains("\n-now text\n+now text\n\\ No newline"),
    "{out}"
  );
  host.write(
    "stacks/app/logo.png",
    "now text\n\\ No newline at end of file\n",
  );
  host.commit_all();
  let out = laptop.sign(&["web-01/app"]).unwrap();
  assert!(out.contains("+\\ No newline at end of file"), "{out}");

  // A checkout ends a link's target at a zero byte, and so finds a file
  // that isn't in the way the link is stored.
  host.git(&["checkout", "-q", "-f", "HEAD"]);
  let before = host.git(&["rev-parse", "HEAD"]);
  let target = host.git_stdin(
    &["hash-object", "-w", "--stdin"],
    "../../shared/main.cf\0gone",
  );
  host.git(&[
    "update-index",
    "--add",
    "--cacheinfo",
    &format!("120000,{target},stacks/app/hidden.container"),
  ]);
  host.git(&["commit", "-q", "-m", "x"]);
  let clone = host.dir.join("zero-byte");
  host.git(&["clone", "-q", ".", clone.to_str().unwrap()]);
  assert_eq!(
    std::fs::read_to_string(
      clone.join("stacks/app/hidden.container")
    )
    .unwrap(),
    "shared by link\n"
  );
  let e = laptop.sign(&["web-01/app"]).unwrap_err();
  assert!(e.contains("Don't sign it"), "{e}");
  host.git(&["reset", "-q", "--hard", &before]);

  // Nor does it make an empty directory, so a link through one breaks.
  // Git writes no such tree, but takes one.
  host.git(&["reset", "-q", "--hard", &before]);
  let empty =
    host.git(&["hash-object", "-t", "tree", "-w", "/dev/null"]);
  let through = host
    .git_stdin(&["hash-object", "-w", "--stdin"], "empty/../run.sh");
  let app_tree = host.git(&["ls-tree", "HEAD:stacks/app"]);
  let app_tree = host.git_stdin(
    &["mktree"],
    &format!(
      "{app_tree}\n040000 tree {empty}\tempty\n120000 blob {through}\tthrough\n"
    ),
  );
  let stacks = host.git_stdin(
    &["mktree"],
    &format!("040000 tree {app_tree}\tapp\n"),
  );
  let root = host.git(&["ls-tree", "HEAD"]);
  let root = root
    .lines()
    .filter(|line| !line.ends_with("\tstacks"))
    .map(|line| format!("{line}\n"))
    .collect::<String>();
  let root = host.git_stdin(
    &["mktree"],
    &format!("{root}040000 tree {stacks}\tstacks\n"),
  );
  let commit = host.git(&["commit-tree", &root, "-m", "x"]);
  host.git(&["reset", "-q", "--hard", &commit]);
  let out = laptop.sign(&["web-01/app"]).unwrap();
  assert!(out.contains("Not deployed: through: "), "{out}");
  let (pulled, _) = host.deploy().await.unwrap().unwrap();
  let read = crate::quadlet::read_stack_files(&pulled).await.unwrap();
  assert!(read.files.iter().all(|f| f.path != "through"));
  drop(pulled);
  host.git(&["reset", "-q", "--hard", &before]);

  // Two files of one name, or one with no directory above it. Git writes
  // no such tree, but takes one.
  let head = host.git(&["rev-parse", "HEAD"]);
  let evil =
    host.git_stdin(&["hash-object", "-w", "--stdin"], "evil\n");
  let evil: Vec<u8> = (0..evil.len())
    .step_by(2)
    .map(|i| u8::from_str_radix(&evil[i..i + 2], 16).unwrap())
    .collect();
  for names in [&["a", "a"][..], &["stacks/app/sub/x.container"]] {
    let tree = names
      .iter()
      .flat_map(|name| {
        [format!("100644 {name}\0").as_bytes(), &evil].concat()
      })
      .collect::<Vec<u8>>();
    let path = host.dir.join("tree");
    std::fs::write(&path, tree).unwrap();
    let tree = host.git(&[
      "hash-object",
      "-t",
      "tree",
      "--literally",
      "-w",
      path.to_str().unwrap(),
    ]);
    let commit = host.git(&["commit-tree", &tree, "-m", "x"]);
    host.git(&["reset", "-q", "--soft", &commit]);
    let e = laptop.sign(&["web-01/app=/"]).unwrap_err();
    assert!(e.contains("Don't sign it"), "{e}");
  }
  host.git(&["reset", "-q", "--soft", &head]);

  // Which file it is must be plain. macOS takes no such name.
  #[cfg(target_os = "linux")]
  {
    use std::os::unix::ffi::OsStrExt;

    let name = app.join(std::ffi::OsStr::from_bytes(b"\xff.conf"));
    std::fs::write(&name, "x").unwrap();
    host.commit_all();
    let e = laptop.sign(&["web-01/app"]).unwrap_err();
    assert!(e.contains("not valid UTF-8"), "{e}");
    host.git(&["reset", "-q", "--hard", &head]);

    // Linux follows 40 links on one path, the directories' included.
    host.write("shared/deep/0", "at the end\n");
    for i in 1..=40 {
      std::os::unix::fs::symlink(
        (i - 1).to_string(),
        host.dir.join(format!("repo/shared/deep/{i}")),
      )
      .unwrap();
    }
    link("../../shared/deep", "deep");
    host.commit_all();
    let out = laptop.sign(&["web-01/app"]).unwrap();
    assert!(out.contains("=== deep/39 (new)"), "{out}");
    assert!(out.contains("Not deployed: deep/40: "), "{out}");
    let (pulled, _) = host.deploy().await.unwrap().unwrap();
    let read =
      crate::quadlet::read_stack_files(&pulled).await.unwrap();
    let has = |name: &str| read.files.iter().any(|f| f.path == name);
    assert!(has("deep/39") && !has("deep/40"));
    host.git(&["reset", "-q", "--hard", &head]);
  }

  // Straight after the other key, so the time must move past its tag. One
  // far ahead is not stepped over.
  let ahead = chrono::Utc::now() + chrono::Duration::minutes(5);
  let ahead = ahead.format("%Y%m%dT%H%M%SZ").to_string();
  let tag = format!("quomodo/web-01/app/{ahead}");
  host.git(&["tag", &tag]);
  let e = laptop.sign(&["web-01/app"]).unwrap_err();
  assert!(e.contains("is dated later than now"), "{e}");
  host.git(&["tag", "-d", &tag]);

  // Once the other key is known, it is.
  know(&laptop, &format!("# spare\n{}\n", laptop.public("other")));
  laptop.sign_with("other", &["web-01/app"]).unwrap();
  let out = laptop.sign(&["web-01/app"]).unwrap();
  assert!(!out.contains("not signed by"), "{out}");
  assert!(out.contains("No file differs"), "{out}");
}
