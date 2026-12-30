//! SSH signatures (OpenSSH's PROTOCOL.sshsig), checked in the agent.
//!
//! `ssh-keygen -Y verify` and `git verify-tag` accept a security key
//! signature made without a touch or a PIN: they print the flags at debug
//! level and `allowed_signers` has no option to require them. The flags are
//! part of what the key signs, so they are read and enforced here.

use anyhow::{Context, anyhow};
use aws_lc_rs::{
  digest::{SHA256, SHA512, digest},
  signature::{
    ECDSA_P256_SHA256_FIXED, ED25519, UnparsedPublicKey,
    VerificationAlgorithm,
  },
};
use base64::{
  Engine as _, engine::general_purpose::STANDARD,
  engine::general_purpose::STANDARD_NO_PAD,
};

const ED25519_KEY: &str = "ssh-ed25519";
const SK_ED25519_KEY: &str = "sk-ssh-ed25519@openssh.com";
const SK_ECDSA_KEY: &str = "sk-ecdsa-sha2-nistp256@openssh.com";

/// The namespace git signs under.
const NAMESPACE: &[u8] = b"git";
const MAGIC: &[u8] = b"SSHSIG";
pub const BEGIN: &str = "-----BEGIN SSH SIGNATURE-----";
const END: &str = "-----END SSH SIGNATURE-----";

/// Set by a security key when it was touched.
const FLAG_TOUCHED: u8 = 0x01;
/// Set by a security key when it checked a PIN or a fingerprint.
const FLAG_VERIFIED: u8 = 0x04;

/// One public key from the policy's `signers`.
#[derive(Debug, Clone)]
pub struct Signer {
  /// The key as OpenSSH encodes it, compared byte for byte.
  blob: Vec<u8>,
  key: Key,
}

#[derive(Debug, Clone)]
enum Key {
  Ed25519 {
    public: Vec<u8>,
  },
  SkEd25519 {
    public: Vec<u8>,
    application: Vec<u8>,
  },
  SkEcdsa {
    public: Vec<u8>,
    application: Vec<u8>,
  },
}

impl Signer {
  /// Parse a public key line, as in an `id_*.pub` file.
  pub fn parse(line: &str) -> anyhow::Result<Signer> {
    let mut words = line.split_whitespace();
    let (Some(kind), Some(encoded)) = (words.next(), words.next())
    else {
      return Err(anyhow!(
        "expected a public key line, '<type> <base64> [comment]'"
      ));
    };
    let blob = STANDARD
      .decode(encoded)
      .context("the key is not valid base64")?;
    let mut reader = Reader(&blob);
    if reader.string()? != kind.as_bytes() {
      return Err(anyhow!("the key does not hold a {kind} key"));
    }
    let key = match kind {
      ED25519_KEY => Key::Ed25519 {
        public: reader.string()?.to_vec(),
      },
      SK_ED25519_KEY => Key::SkEd25519 {
        public: reader.string()?.to_vec(),
        application: reader.string()?.to_vec(),
      },
      SK_ECDSA_KEY => {
        if reader.string()? != b"nistp256" {
          return Err(anyhow!("the key is not on curve nistp256"));
        }
        Key::SkEcdsa {
          public: reader.string()?.to_vec(),
          application: reader.string()?.to_vec(),
        }
      }
      _ => {
        return Err(anyhow!(
          "key type {kind} is not supported, use {SK_ED25519_KEY}, {SK_ECDSA_KEY} or {ED25519_KEY}"
        ));
      }
    };
    reader.finish()?;
    Ok(Signer { blob, key })
  }

  pub fn is_security_key(&self) -> bool {
    !matches!(self.key, Key::Ed25519 { .. })
  }

  /// As `ssh-keygen -l` prints it.
  pub fn fingerprint(&self) -> String {
    fingerprint(&self.blob)
  }
}

fn fingerprint(blob: &[u8]) -> String {
  format!("SHA256:{}", STANDARD_NO_PAD.encode(digest(&SHA256, blob)))
}

/// Check that `armored` is a signature over `message` by one of `signers`,
/// and return that signer. A security key must have been touched, and with
/// `require_pin` must have checked its PIN or fingerprint too.
pub fn verify<'a>(
  armored: &str,
  message: &[u8],
  signers: &'a [Signer],
  require_pin: bool,
) -> anyhow::Result<&'a Signer> {
  let blob = decode_armor(armored)?;
  let mut reader = Reader(&blob);
  if reader.take(MAGIC.len())? != MAGIC || reader.u32()? != 1 {
    return Err(anyhow!("not an SSH signature this agent can read"));
  }
  let public = reader.string()?;
  let namespace = reader.string()?;
  let reserved = reader.string()?;
  let hash = reader.string()?;
  let signature = reader.string()?;
  reader.finish()?;
  if namespace != NAMESPACE || !reserved.is_empty() {
    return Err(anyhow!("the signature was not made by git"));
  }
  let hashed = match hash {
    b"sha256" => digest(&SHA256, message),
    b"sha512" => digest(&SHA512, message),
    _ => return Err(anyhow!("the signature's hash is not SHA-2")),
  };
  let signer = signers
    .iter()
    .find(|signer| signer.blob == public)
    .with_context(|| {
      format!(
        "signed by {}, which is not in this host's signers",
        fingerprint(public)
      )
    })?;

  let mut signed = MAGIC.to_vec();
  for part in [namespace, reserved, hash, hashed.as_ref()] {
    signed.extend_from_slice(&(part.len() as u32).to_be_bytes());
    signed.extend_from_slice(part);
  }

  let mut reader = Reader(signature);
  let kind = reader.string()?;
  let value = reader.string()?;
  match &signer.key {
    Key::Ed25519 { public } => {
      reader.finish()?;
      expect_kind(kind, ED25519_KEY)?;
      if require_pin {
        return Err(anyhow!(
          "'require_pin' is on and {} is not a security key",
          signer.fingerprint()
        ));
      }
      check(&ED25519, public, &signed, value)?;
    }
    Key::SkEd25519 {
      public,
      application,
    } => {
      expect_kind(kind, SK_ED25519_KEY)?;
      let (message, flags) =
        security_key_message(reader, application, &signed)?;
      check(&ED25519, public, &message, value)?;
      check_flags(flags, require_pin)?;
    }
    Key::SkEcdsa {
      public,
      application,
    } => {
      expect_kind(kind, SK_ECDSA_KEY)?;
      let (message, flags) =
        security_key_message(reader, application, &signed)?;
      let mut numbers = Reader(value);
      let mut fixed = [0; 64];
      for half in fixed.as_chunks_mut::<32>().0 {
        let number = numbers.string()?;
        let number = number.strip_prefix(&[0]).unwrap_or(number);
        let start =
          half.len().checked_sub(number.len()).context(TRUNCATED)?;
        half[start..].copy_from_slice(number);
      }
      numbers.finish()?;
      check(&ECDSA_P256_SHA256_FIXED, public, &message, &fixed)?;
      check_flags(flags, require_pin)?;
    }
  }
  Ok(signer)
}

/// What a security key signs in place of `signed`, and its flags.
fn security_key_message(
  mut reader: Reader,
  application: &[u8],
  signed: &[u8],
) -> anyhow::Result<(Vec<u8>, u8)> {
  let flags = reader.take(1)?[0];
  let counter = reader.u32()?;
  reader.finish()?;
  let mut message = digest(&SHA256, application).as_ref().to_vec();
  message.push(flags);
  message.extend_from_slice(&counter.to_be_bytes());
  message.extend_from_slice(digest(&SHA256, signed).as_ref());
  Ok((message, flags))
}

fn expect_kind(kind: &[u8], expected: &str) -> anyhow::Result<()> {
  if kind == expected.as_bytes() {
    Ok(())
  } else {
    Err(anyhow!("the signature is not a {expected} signature"))
  }
}

fn check(
  algorithm: &'static dyn VerificationAlgorithm,
  public: &[u8],
  message: &[u8],
  signature: &[u8],
) -> anyhow::Result<()> {
  UnparsedPublicKey::new(algorithm, public)
    .verify(message, signature)
    .map_err(|_| anyhow!("the signature does not match its contents"))
}

/// Only after the signature is checked: the flags are part of it.
fn check_flags(flags: u8, require_pin: bool) -> anyhow::Result<()> {
  if flags & FLAG_TOUCHED == 0 {
    return Err(anyhow!(
      "the security key was not touched for this signature"
    ));
  }
  if require_pin && flags & FLAG_VERIFIED == 0 {
    return Err(anyhow!(
      "'require_pin' is on and the security key did not check a PIN for this signature"
    ));
  }
  Ok(())
}

fn decode_armor(armored: &str) -> anyhow::Result<Vec<u8>> {
  let body = armored
    .trim_end()
    .strip_prefix(BEGIN)
    .and_then(|rest| rest.strip_suffix(END))
    .context("the SSH signature block is incomplete")?;
  STANDARD
    .decode(body.split_ascii_whitespace().collect::<String>())
    .context("the SSH signature is not valid base64")
}

const TRUNCATED: &str = "malformed SSH key or signature";

/// Reads OpenSSH's wire format.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
  fn take(&mut self, len: usize) -> anyhow::Result<&'a [u8]> {
    let (taken, rest) =
      self.0.split_at_checked(len).context(TRUNCATED)?;
    self.0 = rest;
    Ok(taken)
  }

  fn u32(&mut self) -> anyhow::Result<u32> {
    let bytes = self.take(4)?.try_into().context(TRUNCATED)?;
    Ok(u32::from_be_bytes(bytes))
  }

  fn string(&mut self) -> anyhow::Result<&'a [u8]> {
    let len = self.u32()?;
    self.take(len as usize)
  }

  fn finish(self) -> anyhow::Result<()> {
    if self.0.is_empty() {
      Ok(())
    } else {
      Err(anyhow!(TRUNCATED))
    }
  }
}
