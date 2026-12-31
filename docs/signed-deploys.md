# Signed deploys

An optional setting on the agent. With it on, a host only deploys a commit
you signed for it, best with a hardware key. Someone who gets into Core, the
git server or an API key can still stop your containers, but can't choose
what the host runs. It is off by default, and each agent has its own.

Day to day:

1. You merge a change as usual. Core shows the Stack as `awaiting signature`,
   and what you signed before keeps running. That is not a failure: a
   Procedure, Action or ResourceSync that deploys it reports success and
   carries on.
2. You run `quomodo-sign` in a clone of the repo. It shows what changed since
   the last signed deploy, you touch your key, and it pushes a signed tag.
3. The push webhook deploys the Stack, or the next deploy does.

Status, stats, logs, start, stop and restart work as before.

[What it doesn't cover](../SECURITY.md#signed-deploys) is in SECURITY.md. Read
it before you rely on this.

## Turn it on

Core and the agent both need a release that has this, and the host needs `git`
2.32 or newer.

1. Make a key, if you have none. On a FIDO2 security key:

   ```sh
   ssh-keygen -t ed25519-sk -f ~/.ssh/deploy
   git config --global user.signingkey ~/.ssh/deploy
   ```

   Add `-O verify-required` to be asked for the key's PIN each time. The
   ssh-keygen that comes with macOS can't use a security key:
   `brew install openssh` first, and run
   `"$(brew --prefix openssh)/bin/ssh-keygen"`.

   Make one on a second security key too, and list both. If you lose the only
   one, you have to [turn this off](#turn-it-off) to deploy.

2. On the host, as root, write `/etc/quomodo/signed-deploys.toml`:

   ```toml
   # The name signatures for this host carry. Give every agent its own.
   host = "web-01"

   # Public keys, each as in the .pub file.
   signers = [
     "sk-ssh-ed25519@openssh.com AAAA... laptop",
     "sk-ssh-ed25519@openssh.com AAAA... spare",
   ]

   # Refuse a signature made without the key's PIN.
   # require_pin = true

   # Every Stack this host may deploy.
   [[stack]]
   name = "app"
   repo = "https://git.example.com/me/infra"
   run_directory = "stacks/app"
   # If the Stack has this on, on Core.
   # skip_secret_interp = true
   ```

   `signers` takes `sk-ssh-ed25519@openssh.com`,
   `sk-ecdsa-sha2-nistp256@openssh.com` and `ssh-ed25519` keys, so no RSA.
   `host` and `name` may hold letters, digits, `_`, `-` and `.`. `repo` starts
   with `https://` or `http://` and holds no token: Core sends it, or set it
   under `[[git_provider]]` in the agent's config.

   The file, and every directory above it, must belong to root and be
   writable by nobody else. A rootless agent has to be able to read it, so
   `chmod 644` it. The agent reads it on every deploy: a change needs no
   restart. A mistake in it refuses deploys and says why. It doesn't
   disconnect the agent or stop anything.

3. Add one line to the agent's `config.toml`, above any `[[...]]` section,
   and restart the agent:

   ```toml
   signed_deploys = "/etc/quomodo/signed-deploys.toml"
   ```

   Nothing that runs is touched. The agent logs the host name and the key
   fingerprints it goes by.

4. On your own machine, install the signing command from the same release:

   ```sh
   VERSION=v0.9.0   # the release the agent runs
   curl -fLo ~/.local/bin/quomodo-sign https://raw.githubusercontent.com/LoganRupe/quomodo/$VERSION/scripts/quomodo-sign
   chmod +x ~/.local/bin/quomodo-sign
   ```

   It is one Python file with no dependencies. It needs git, Python 3.9 and
   OpenSSH 8.2, and finds Homebrew's `openssh` on macOS by itself. Update it
   when you update the agents.

5. Sign each Stack once, with its run directory:

   ```sh
   quomodo-sign web-01/app=stacks/app
   ```

## Sign a deploy

In a clone of the repo:

```sh
quomodo-sign              # every Stack signed before that changed
quomodo-sign web-01/app   # one Stack
```

It fetches, takes the newest commit on the remote's default branch, and shows
each file the host would install that differs from the last signed deploy. It
reads them from git's own objects, follows symlinks as the agent does, and
prints control characters as codes, so a file can't hide a line from you. The
first time, it shows every file. Then it asks, once per Stack.

What it shows is what you approve, so read it. A binary file, or one over
1 MiB, shows as its size and sha256 only.

- **Another branch or commit:** `--commit origin/next`, as that branch is on
  the remote now. The command Core shows names the commit it shows the files
  of.
- **Going back:** sign the older commit again, with
  `quomodo-sign web-01/app --commit <hash>`. The old signature doesn't work
  twice. Core then shows the newer commit as awaiting a signature.
- **More than one key:** put the public keys, one per line, in
  `~/.config/quomodo/signers`. Without that, it only trusts your own key's
  signatures as "the last signed deploy", and tells you if your clone has seen
  a newer one it can't check.

A signature is a git tag, `quomodo/<host>/<stack>/<UTC time>`. Its message
names the run directory, and holds a SHA-256 over the path, contents and
executable bit of every file the host is to install. You can delete old ones.
Keep the newest of each Stack: without it, the host has nothing to deploy.

Your clone remembers the last signed deploy of each Stack it has seen. If its
tag is gone from the remote, `quomodo-sign` says so, and still compares with
it. A new clone can't know about a tag that was deleted before you made it.

A Stack's webhook URL doesn't change: it also runs for the newest signature
of that Stack. If the agent refuses that signature, the webhook does nothing,
and deploying the Stack says why. A tag is no push to a branch, so to have a
signature run a Procedure or an Action, put `__ANY__` in its webhook URL in
place of the branch. It then runs for every push. If your git server filters
its webhooks by branch, let `quomodo/*` tags through.

## What the host checks

For a deploy, the agent finds the newest tag for its host name and the Stack,
and only that one. It refuses the deploy if:

- the tag is not signed, or not by a key in `signers`
- a security key signed it without a touch, or without its PIN when
  `require_pin` is on
- the name inside the signed tag is not the name it was pushed under, so a
  signature for another host, Stack or time is no use
- it is older than one the host deployed before, or dated over an hour ahead
- its run directory, or the Stack's repo, run directory or
  `skip_secret_interp` on Core, is not what the policy says
- the files it reads from the signed commit are not exactly those
  `quomodo-sign` read

It clones the signed commit from the repo in the policy into a new directory
only it can enter, and deploys from there. No hook, filter, submodule or
leftover file from an earlier clone takes part, and `.gitattributes` changes
nothing, so a Git LFS file is installed as its pointer. A symlink is followed
only along paths in the commit. A file name that is not valid UTF-8 stops the
deploy, and so does a git command that takes over 10 minutes.

It refuses what Core could use to get round this:

- **Pre and post deploy commands**, and a linked Repo's `on_clone`, `on_pull`
  and environment. Clear them on Core, and put the command in a unit file,
  such as `ExecStartPre=`, where it is signed.
- **Repo resources** on this Server. They clone, and run commands, wherever
  Core says.
- **DestroyStack and PruneSystem.** Both delete data, and neither has a commit
  to sign. Do them [by hand](#remove-a-stack).

Pruning images still works. It keeps every image an installed unit names.

## Why the agent checks the touch itself

`git verify-tag` and `ssh-keygen -Y verify` accept a security key's signature
made without a touch or a PIN. The signature says whether there was one, and
they only log it. An `allowed_signers` file has no option to require it. So
malware on your laptop could sign with the key plugged in, and both would pass
it. The agent checks the signature itself, and refuses one without a touch
from any security key.

A key in a file, with no hardware behind it, works too. It is only as safe as
the machine it is on.

## Remove a Stack

Deleting the Stack on Core leaves it running on the host. As root, with the
units and secrets the Stack has:

```sh
systemctl stop app.service
rm -r /etc/containers/systemd/app
systemctl daemon-reload
podman secret ls --format '{{.Name}}' | grep '^app_'   # then podman secret rm each
rm /var/lib/quomodo/state/app.json
```

Leave `/var/lib/quomodo/signed/app.json`. It is how the host knows an old
signature from a new one. Take the Stack out of the policy too.

## Turn it off

Log in to the host, remove the `signed_deploys` line from the agent's
`config.toml` and restart the agent. The next deploy takes the latest commit,
signed or not. Core can't do this for you, and neither can your key, so keep a
way to log in that doesn't depend on either.

## When it refuses

| The deploy says | What to do |
| --- | --- |
| `Waiting for a signature` | Nothing is wrong. Run the command it shows. |
| `Stack 'app' is not in this host's signed deploys policy` | Add it to the policy. |
| `not in this host's signers` | Someone else signed the newest tag, or your new key isn't in the policy. Find out which. To delete the tag: `git push origin :refs/tags/<tag>`. |
| `it is older than ..., which this host has already deployed` | The newest tag was deleted, or the git server is hiding it. Sign again. |
| `it is dated ..., and this host's clock says ...` | Fix the clock that is wrong, and sign again. If yours was over an hour ahead, `quomodo-sign` gives the command that deletes the tag first. |
| `this host reads other files from its commit than the signer was shown` | `quomodo-sign` and the agent are of different releases, or someone made a commit that the two read differently. Update both and sign again: `quomodo-sign` then shows every file. If it is refused again, find out who made the commit. |
| `... and Core read ... Deploy again` | A signature came in while Core was preparing the deploy. If it says so each time, Core is older than the agent: update it. |
| `must be owned by uid 0` or `must not be writable` | `chown root:root` and `chmod go-w` the path it names. |
| `... is damaged` | The host lost its record of the newest tag. Check on your own machine that the newest tag is yours, then delete the file it names. |
