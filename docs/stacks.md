# Stacks

A Stack is a directory in git holding podman quadlet files: `.container`,
`.pod`, `.network`, `.volume`, `.image`, `.build` and `.kube` units, plus any
config files they mount and any build contexts they use. The Stack resource
names the repo, branch and `run_directory`. `run_directory` is relative to the
repo root; leave it empty, or set `/`, for the root itself. It can't leave the
repo through `..` or a symlink, and its text files can't total more than 7 MiB.

Deploying copies the directory to `/etc/containers/systemd/<stack>/` on the
Server, runs `systemctl daemon-reload`, and starts or restarts the units
whose inputs changed. [`example/stack`](../example/stack) is a small working
stack.

To share a directory between stacks in one repo, commit a symlink to it in the
run directory. With `run_directory = "app"`, a link `app/smtp-relay` to
`../smtp-relay` deploys the files in `smtp-relay/` as part of the stack, under
`smtp-relay/`. A linked unit belongs to that one stack, and unit names must be
unique on a host, so two stacks on one host can share config files and build
contexts this way but not the same unit. A symlink that leaves the repo, leads
into `.git`, has no target or leads back to a directory holding it is skipped,
and the deploy log names it. If the repo uses a sparse checkout, include the
link's target in it.

## Secrets

Plain configuration goes in the files themselves: they are in git, so a
domain or a port is just written where it is used. `[[NAME]]` in a text file
is always a secret. Core reads it at deploy time from the Stack's
`secrets_collection` in the secret store ([secrets.md](secrets.md)).
`[[NAME]]` reads the item's password; `[[NAME.field]]` reads one of its
custom fields. The item's Username field is never read: a username is not a
secret, so write it in the unit file.

Secrets follow two rules, so a value never lands in a file under `/etc`:

- In a unit file, a secret may only appear on a `Secret=` line:
  `Secret=[[DB_PASSWORD]],type=env,target=POSTGRES_PASSWORD`. The agent
  creates the podman secret `<stack>_DB_PASSWORD` and the line points at it.
  A secret anywhere else in a unit file fails the deploy.
- A config file that contains a secret must be mounted as a secret:
  `Secret=file:config.yml,type=mount,target=/etc/app/config.yml`. Core
  interpolates it in memory and the agent creates the podman secret
  `<stack>_config.yml`. The file itself is not written to the quadlet
  directory. A config file holding a secret that no unit mounts this way
  fails the deploy.

Podman secret names keep `[A-Za-z0-9_.-]`; any other character in the stack
name or path becomes `_`.

Set `skip_secret_interp = true` on a Stack to install its files without
resolving `[[NAME]]`.

Quomodo has no Variables. Komodo's global Variables lived in the database,
outside git; they were removed in v0.2.0. A `[[variable]]` block in a
ResourceSync file is ignored.

## Files that are not text

Binary files and text files over 1 MiB are copied byte for byte. They are
never interpolated, never shown in the UI, and cannot be a `Secret=file:`.
File modes are copied too, so a script in a build context stays executable.

## What a deploy restarts

`DeployStackIfChanged` does nothing unless a file, its executable bit, or a
resolved secret value changed, or the stack is not running. It also skips a
stack that another action, such as a deploy, is still running on. Files that
changed after that action started deploy on the next run.

It decides before the call returns. With nothing to deploy, the call returns a
finished Update with no id and a log stage of `Diff stack files` (unchanged)
or `Deploy skipped` (busy). That Update is not stored, so it doesn't show in
the updates list. Otherwise it returns the stored `DeployStack` Update, which
you can follow by its id. `BatchDeployStackIfChanged` returns one of these per
stack.

To see what changed before deploying, open the Stack's Info tab. Its Changes
view diffs each file against the copy from the last deploy, as of Core's last
refresh of the repo, and lists new and removed files. Files shows the latest
files and Deployed the ones from the last deploy. A ResourceSync's Pending tab
lists the same changed files under each Stack it will deploy.

When it does deploy, and for a plain `DeployStack`:

- A changed `.container` or `.kube` restarts only that unit.
- A changed `.pod` restarts the pod; its members follow it.
- A changed `.network`, `.volume`, `.image` or `.build` restarts every unit
  that references it.
- A changed config file restarts the units that bind-mount it.
- A changed file in a `.build` context rebuilds the image and restarts the
  containers using it. Files the build's `.containerignore` or
  `.dockerignore` excludes don't count.
- A config or build context file that only gained or lost its executable bit
  (`chmod +x`) counts as changed. Its contents are the same, so the Changes
  view doesn't list it.
- A changed secret value restarts the units that reference it.
- A unit that failed, or never started, starts again even with nothing
  changed. A unit that ran and exited on its own, like an init container,
  is left alone.

A deploy waits for `systemctl start` as long as the stack's longest
`TimeoutStartSec=` plus a minute, and at least 10 minutes. A first start
that pulls large images, or a rootless one that re-owns every image layer
for the user's namespace, can take that long; give such a unit a
`TimeoutStartSec=` that covers it.

A stack can reference a unit file from another stack on the same Server,
such as `Network=app.network` from the stack that owns `app.network`.
Stacks deploy in parallel, so the deploy waits up to 5 minutes for the
other stack to install that file before it starts anything, then goes
ahead with a warning.

Pass `services` to `DeployStack` to restart named units only, whether they
changed or not. `auto_pull = true` pulls every container image before the
restart. `ignore_units` leaves units out of the stack's health state, for
example an init container that exits.

A `.build` only reruns when its files change, and then podman reuses its
layer cache, so a step like `RUN apk update && apk upgrade` doesn't fetch
anything new. Pass `no_cache = true` to `DeployStack` (in the UI, tick
"Rebuild images without cache" in the Deploy dialog, or pick "Deploy and
rebuild images" from the Deploy button's menu on a first deploy or with
confirm dialogs off) to rebuild every
`.build` in scope from scratch: all of the stack's, or with `services`,
the `.build` each named unit's `Image=` points at. For the length of the
build the agent adds a `PodmanArgs=--no-cache` drop-in,
`<name>.build.d/quomodo-no-cache.conf` at the top of its quadlet directory
(`/etc/containers/systemd`, or `~/.config/containers/systemd` for a
rootless agent), outside any build context, then removes it. The drop-in
also sets `RemainAfterExit=yes`, so the build's service stays active after
the rebuild and restarting a container that needs it doesn't build again.
If a file is already at that path, the agent refuses the deploy before
changing anything: an agent restarted mid-rebuild can leave one behind, and
it has to be removed by hand. If a rebuild fails, the deploy fails, but its
other restarts still run, and a `.build` that didn't get to build and whose
files changed restarts with its containers as in a deploy without
`no_cache`. The Update's Rebuild Images stage shows the build
command and the image ID before and after. A container using the image,
through `Image=<name>.build` or any of its `ImageTag=`s, restarts only if it doesn't
already run the rebuilt image, even when the deploy also changed the
build's files. A rebuild with no time-dependent step can still produce a
new ID, for example when a package mirror changed, so expect a restart
then.
`BatchDeployStack` takes `no_cache` too.

On a Server that only takes [signed deploys](signed-deploys.md), every deploy
installs the newest signed commit, not the latest one. While the latest files
are not signed, the Stack shows as `awaiting signature`, and
`DeployStackIfChanged` returns a finished Update with a `Waiting for a
signature` stage.

## One-shot containers

Quadlet runs a container with `--rm`, so a container a timer starts, like
a nightly backup with `StartWithPod=false` and `Type=oneshot`, only exists
while it runs. Between runs the Server's Containers tab doesn't list it,
and the Stack lists its unit as Idle when systemd reports no failure.
Idle one-shot units do not make the stack unhealthy. This applies to
`Type=oneshot` without `RemainAfterExit=yes`.

The agent checks the service's systemd state and result, plus installed
and loaded timers that trigger it. A failed run, a missing or masked
service, or a stopped or failed timer makes the stack unhealthy. The unit
page shows the service
result and each timer's state. A masked timer with the same name as the
service also makes it unhealthy. Masking hides a timer's explicit `Unit=`
target from systemd, so a masked timer with a different name cannot be
associated with its service.

A one-shot without a timer can also be Idle,
for example a job started manually. Idle does not mean it has run before.
If systemd cannot be queried, or the agent predates this support, the unit
reports Unknown and the stack's state comes from its other units. `ignore_units` still excludes a unit from stack health.

A deploy doesn't start a `Type=oneshot` unit, even when its file changed:
its timer, or a unit that needs it, starts it, and the new file applies
from that run. To run it now, use Run on the unit's page (click it in the
Stack's Services), or name it in `services` to run it as part of a deploy.
Either waits for the run to finish and fails if it fails. A one-shot
with `RemainAfterExit=yes`, such as an init container other units wait
on, restarts like any other unit.

A container that runs the image a `.build` makes must say
`Image=<name>.build`, not the build's `ImageTag=`. Quadlet only builds the
image before starting the container when `Image=` names the `.build`
unit. With the tag instead, nothing builds it, and a deploy logs a
warning that says which line to change. Auto pull and Pull never pull a
`localhost/` image or the tag a `.build` in the stack makes.

Pruning images, by hand or with the Server's Auto Prune Images, keeps every
image a unit under the quadlet directory names: a `.container`'s `Image=`,
an `.image`'s `Image=` and the tag a `.build` makes. The image is still
there when the timer next starts the container. Images named only in a
`.kube` unit's YAML are not kept.

## Unit names

Quadlet names each systemd service after its unit file's name alone, not
the directory the file is in. `web.container` in two stacks on one host
would be one `web.service`, and `Network=app.network` could mean either
stack's file. A deploy fails if any of its units would share a service with
a unit file already under the quadlet directory, from another stack or put
there by hand. Prefix unit files that recur across stacks with the stack
name, for example `forgejo-newt.container`.

## User namespaces

Podman's `UserNS=auto` picks a new uid range each time a container is
created, and quadlet recreates the container on every start. After a reboot
or a redeploy, files a container wrote into a volume can belong to someone
else's uids and read as `nobody`.

The agent hands out fixed ranges instead. Every `.pod`, and every
`.container` that is not in a pod, gets its own 65536-id slice of the
`containers` subordinate range in `/etc/subuid` and `/etc/subgid`. The agent
picks the slice the first time it sees the unit, records it in
`/var/lib/quomodo/idmap.json`, and writes it into the installed unit as
`UIDMap=` / `GIDMap=`. A slice is never handed back: destroy a stack and
deploy it again, and its volumes keep their owners.

What the agent does with each `UserNS=` setting:

| In the unit | Result |
| --- | --- |
| No `UserNS=` | A fixed slice |
| `UserNS=auto`, with or without `size=`, `uidmapping=`, `gidmapping=` | A fixed slice, carve-outs kept, at most 65536 ids wide |
| A pod member with no `UserNS=` | Shares the pod's namespace |
| A pod member with `UserNS=auto` | Error. Podman would run it in the host namespace |
| `host`, `keep-id`, `nomap`, `ns:`, `container:`, or an explicit `UIDMap=` / `GIDMap=` | Left alone |

A carve-out (`uidmapping=C:H:S`) may not map onto the ids slices are taken
from, or it would share them with another unit. The deploy fails if it does.

A [rootless agent](install.md#rootless-agent) takes its slices from its
user's own subordinate ids instead of `containers`, and records them in
`~/.local/share/quomodo/idmap.json`. In a rootless unit, the host side of
`UIDMap=` and `GIDMap=` counts in the user's namespace: 0 is the user and
1 onwards are the user's subordinate ids, every range of theirs in
`/etc/subuid` order. Slices start at 1. A carve-out may only map onto the
user, as `uidmapping=1000:0:1`, which makes container uid 1000 the user on
the host.

Rootless quadlets written by hand often leave out `UserNS=`, so the
container's root is the user, and their volumes hold files owned by the
user. Deployed through Quomodo, such a unit gets a slice, and those files
read as `nobody` inside it. Set `UserNS=` (empty) to keep the user as root,
or `UserNS=keep-id` to run as the user, before the first deploy.

Outside Quomodo, podman's `:idmap` mount option is the usual fix. A volume
mounted with `Volume=data.volume:/data:idmap` keeps the same file owners
whatever uid range the container got, so `UserNS=auto` stops turning them
into `nobody`. The agent passes `Volume=` options through as written, so
`:idmap` works alongside a fixed slice too. It needs a filesystem that
supports idmapped mounts (ext4, xfs and btrfs do; NFS does not) and has to be
on every mount. The fixed slices need neither.

## Resource usage

With stats monitoring on for a Server, its agent measures CPU and memory
for each running container from the container's cgroup. It starts no extra
process. Core adds the numbers up per pod, per Stack and per agent. On a
rootless agent, the agent total is that user's containers.

- CPU is in cores. 1.5 means one and a half cores, averaged since the
  last poll.
- Memory is the working set: `memory.current` less the reclaimable
  `inactive_file` page cache, which is how `podman stats` counts it. A limit
  shows when the container's own cgroup has one (`memory.max`), as with
  podman's `--memory`. A limit set only on the systemd service doesn't show.
- A pod's numbers include its infra container.
- A number that can't be measured shows as a dash, never 0. That happens on
  the first poll after a container starts (CPU needs two samples), on a host
  without cgroup v2, with stats monitoring off, or with an agent older than
  this feature. If any running container in a pod or Stack has no reading,
  the total is blank rather than a partial sum.
- Rootless agents get CPU even when the cpu controller isn't delegated to
  the user. Memory needs the memory controller, which systemd delegates by
  default.

The numbers are off by default. Turn them on with **Show Stats** on a Stack's
page, which also adds a **Stats** tab charting the Stack's history, **Show
Stack Stats** on the Stacks list and the dashboard, and the existing **Show
Server Stats**, which fills in each agent's row in the Host table. The Stats page shows where a host's memory goes by Stack, and its
history charts switch between hosts, agents and Stacks. A rootless agent's
Stats tab has a **This agent** view.

Each agent's usage and each Stack's is kept with the server stats history,
for as long as `keep_stats_for_days` (0 keeps it forever). A Stack's history
follows it: after a move to another Server, its charts still show what it
used before the move. Reading that history needs Read on the Stack only, not
on the Servers it ran on. Host CPU, memory and disk, and the alerts on them, are
unchanged: agents on one machine still report the whole host, and agent
totals won't add up to it, since the kernel, page cache and other processes
sit outside any container.

## Resource files

Stacks, Servers, Procedures and the rest can live in git as ResourceSync TOML.
A Stack:

```toml
[[stack]]
name = "app"
tags = ["auto-deploy"]
[stack.config]
server_id = "web-01"
git_provider = "github.com"
git_account = "deploy-bot"
repo = "me/infra"
branch = "main"
run_directory = "stacks/app"
secrets_collection = "app"
auto_pull = true
```

A Procedure that runs on a push webhook and on a schedule can sync these files
and then deploy whatever changed:

```toml
[[procedure]]
name = "update-stacks"
config.schedule_format = "Cron"
config.schedule = "0 */15 * * * *"
[[procedure.config.stage]]
name = "Sync"
enabled = true
executions = [
  { execution.type = "RunSync", execution.params.sync = "infra", enabled = true },
]
[[procedure.config.stage]]
name = "Deploy"
enabled = true
executions = [
  { execution.type = "BatchDeployStackIfChanged", execution.params = { pattern = "*", tags = ["auto-deploy"] }, enabled = true },
]
```

`DeployStackIfChanged` treats a stack that is not running as changed. The
tag filter is what stops a new stack from starting on merge, or a stack you
stopped on purpose from coming back. Tag a stack after its first manual
deploy.
