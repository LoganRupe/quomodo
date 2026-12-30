# Security

## Reporting a vulnerability

Report it privately with the "Report a vulnerability" button on the
repository's Security tab. Please don't open a public issue for it.

Only the latest release gets fixes.

## Upstream fixes

Quomodo is a hard fork of Komodo v2.3.3. It does not merge upstream. When
Komodo publishes a security fix to code Quomodo still has, the fix is
cherry-picked by hand into a new release. A Komodo advisory about something
Quomodo removed (docker, compose, terminals, the inbound Periphery listener,
Builds, Deployments) does not apply.

## Trust model

Know these before you deploy it:

- **The agent is root.** It writes `/etc/containers/systemd`, drives systemd
  and rootful podman, and runs a Stack's pre- and post-deploy commands as
  root. Anyone who can deploy a Stack to a Server, or edit the git branch
  that Stack reads, is root on that host. Give write access on Stacks,
  Servers and their repos accordingly. This applies to API keys and webhook
  secrets too. [Signed deploys](#signed-deploys) narrow it.
- **Agents only connect over TLS.** The agent dials Core and both run a
  Noise handshake with their key pairs: Core checks the agent's public key
  against its Server, and the agent pins Core's key on first contact. The
  handshake authenticates but does not encrypt, and the session after it
  carries resolved secret values. So the agent only accepts `wss://`
  addresses and refuses to start on `ws://` or `http://`. It always verifies
  Core's certificate, against the system roots or a CA file you give it;
  there is no switch to turn verification off.
- **Where secrets live.** Secret values are never stored in mongo, in the repo
  clone, or in a file under `/etc/containers/systemd`. Core holds them in
  memory during a deploy and sends them to the agent. The agent creates
  podman secrets with podman's default file driver, which stores them
  unencrypted under `/var/lib/containers/storage/secrets`, readable by root.
  Core's own bootstrap secrets (database password, JWT secret, vault
  credentials) are root podman secrets on the Core host in the same way. When
  Core serves TLS itself, its private key is a file in the host directory
  you mount, so it can be renewed in place; keep that directory root-only.
- **Core can read the vault.** With the Vaultwarden provider, Core holds an
  API key and master password that decrypt every collection the service
  account can see. Limit that account to the collections Stacks use.
- **Alerters send outbound.** Core posts alerts to the endpoints you
  configure. Keep webhook tokens in the secret store with `[[NAME]]`;
  a token typed straight into an endpoint url is stored in mongo.
- **Agents listen on nothing.** There is no inbound port, passkey or
  terminal on an agent host.

## Signed deploys

An agent can be set to only deploy commits signed for its host, so Core, the
git server or an API key alone can't choose what it runs. It is off by
default. [docs/signed-deploys.md](docs/signed-deploys.md) has the setup and
what the agent checks.

It covers which files a host installs, and the commands in them. It does not
cover:

- **Secret values.** They come from the vault through Core, and nobody signs
  them. Whoever controls Core or the vault can change any value a signed file
  refers to, including text put into a `Secret=file:` config. If a value can
  make a program run something, such as a command in a config file, keep it
  out of the secret and in the signed file.
- **Image tags.** `Image=docker.io/library/caddy:2` is whatever the registry
  says it is that day. Pin a digest, `Image=...@sha256:...`, to sign the image
  too. The same goes for `FROM` and downloads in a `.build`.
- **The agent itself.** Signing says nothing about the binary. Whoever
  releases it, or can replace `/usr/local/bin/quomodo-agent`, is past the
  check. So is root on the host.
- **Availability.** Core can still stop and restart units, withhold a deploy
  or show you something false. The git server can hide a tag. Neither can make
  the host run something unsigned, or go back to an older signature, as long
  as `/var/lib/quomodo/signed` is kept: a host restored from a backup, or set
  up again, accepts the newest tag it is shown.
- **What Core can read.** Container logs, processes and image names, as
  without it.
- **Other agents on the host.** The setting is per agent. A second one without
  it, such as a user's rootless agent, still deploys what Core says, as that
  user. A rootless agent reads its config from a directory its own user can
  write, so a container that breaks out to that user can turn it off.
- **Your own machine.** A touch approves what the signing command shows you.
  Malware there could show one thing and sign another.

A signature names its commit by git's SHA-1 hash, and holds a SHA-256 of the
files. The signing command still tells which files changed by git's hash, so
that rests on git's detection of SHA-1 collisions. A repo made with
`--object-format=sha256` can't be deployed from.
