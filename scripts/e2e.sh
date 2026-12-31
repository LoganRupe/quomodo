#!/usr/bin/env bash
# End-to-end test of Quomodo without root on the docker host.
#
# What it stands up (all throwaway, all torn down on exit unless KEEP=1):
#   - FerretDB (sqlite) as the database, in docker
#   - Core, the release binary, bound to the docker bridge address
#   - a privileged Fedora container with systemd as PID 1 + podman, running the agent
#   - a bare git repo served over HTTP with a small quadlet stack
# What it proves:
#   0. the agent refuses a ws:// Core address
#   1. the agent dials in over wss:// (Core's cert from a throwaway CA) and
#      the Server shows Ok
#  1b. a renewed certificate written over the old files is served without a
#      Core restart; the connected agent stays Ok and reconnects on the new one
#  1c. an Alerter with a Custom webhook gets TestAlerter, then a real
#      ServerUnreachable alert when the agent stops, and the resolved alert
#      when it comes back; an [[alerter]] in a ResourceSync file is created
#      by RunSync, and a RunSync restricted to it deploys no other Stack
#      in the file; a RunSync whose deploy errors on a missing secret
#      succeeds, and that DeployStack's Update is closed as failed; so is
#      that of a push webhook's deploy and of a scheduled Action that error;
#      WriteSyncFileContents can't write outside a files on
#      host sync's directory through .., an absolute path or a symlink
#  1d. a Stack's run_directory of / reads its repo root; .., .git and a
#      symlink out of the repo are refused, and a commit that is an
#      absolute path leaves that directory alone
#   2. DeployStack installs the quadlet units, systemd starts them, podman runs
#      them; every pod and standalone container gets its own fixed user
#      namespace slice, a pod member shares the pod's; every container and pod
#      unit reports CPU and memory, and the stack's usage is recorded
#   3. DeployStackIfChanged is a no-op with nothing changed, and skips a
#      stack that is mid deploy
#   4. a changed unit file redeploys only that unit, on the same slice
#   5. a changed bind-mounted config file restarts the unit that mounts it
#   6. a .build unit builds from its context; binary and >1 MiB files are
#      installed byte for byte, executables stay executable, and a hash
#      that counts blobs still short-circuits DeployStackIfChanged
#   7. a changed text file in the build context rebuilds the image and
#      restarts its container, and nothing else
#   8. a changed binary file in the build context does the same
#   9. a changed file the build's .containerignore excludes does not rebuild
#  9e. a commit that only runs chmod +x on a mounted file and a build context
#      file restarts the units reading them and nothing else, then nothing
#      again; a state file from an agent that didn't record modes restarts
#      nothing for the files already executable
#  9c. DeployStack with no_cache rebuilds the .build through a drop-in it
#      removes after, shows a Rebuild Images stage with the old and new
#      image IDs, and restarts the container once; a reproducible build
#      named by its container keeps the same image and the container, and
#      a file the agent didn't write at the drop-in path is refused
#  9a. a container whose Image= is a .build's tag instead of the .build file
#      deploys with auto pull on: the tag is not pulled and the deploy warns
#      to use Image=<name>.build
#  9b. a Type=oneshot unit deploys without running, and runs when a deploy
#      names it or StartStack (the unit's Run) names it; PruneImages keeps its image and
#      a stopped unit's, neither having a container, and removes an image
#      nothing uses, under both its names
#  9d. a symlink to another folder of the repo deploys that folder's unit,
#      text and binary files; one out of the repo is skipped and the deploy
#      names it
#  10. DestroyStack removes units and the directory
#  11. a second agent running as the lingering user alice reports the same
#      host as the root agent, keeps that host and its user on Core while
#      disconnected, and deploys a stack rootless: units under ~/.config/containers/systemd, `systemctl --user`,
#      slices counted up from alice's own subordinate ids (her default range
#      first, then the one added after it), a carve-out onto alice herself,
#      units wanted by multi-user.target installed for default.target and
#      back after a host restart with nobody logged in, no host ports below
#      ip_unprivileged_port_start, a second stack reusing the unit names
#      refused, a stack joining another's network deployed in parallel
#      ahead of it, a failed unit started again by a redeploy with no
#      changes, and a destroy that keeps the slices
#  12. with signed_deploys on, a Stack nobody signed waits, and that is no
#      failure, also one deployed before that or created while the agent
#      was away; quomodo-sign signs it and the
#      push webhook deploys it; what is merged after that waits, also a
#      chmod +x alone, while the signed commit keeps running and restarts;
#      signing an older commit goes
#      back to it, by a webhook or a ResourceSync. Refused: a tag by another
#      key, an older tag, a pre deploy command, another run directory,
#      DestroyStack, PruneSystem and CloneRepo. A rootless agent refuses a
#      policy its own user can write.
#      Removing the line from the agent's config turns it off, for a Stack
#      nobody ever signed too
#
# Usage: scripts/e2e.sh              (from the repo root; needs docker, cargo, python3, openssl)
#        KEEP=1 scripts/e2e.sh       (leave everything running for a look)
#        SKIP_BUILD=1 scripts/e2e.sh (use the binaries already in target/release)
#        scripts/e2e.sh down         (remove what a KEEP=1 run left)
# On macOS it runs itself in a Linux container (scripts/e2e/runner.Dockerfile)
# on the docker VM's host network, building into a docker volume. KEEP=1
# leaves that container running too, with Core inside it.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
RUNNER=quomodo-e2e-runner

if [ "$(uname -s)" = Darwin ]; then
  docker rm -f "$RUNNER" >/dev/null 2>&1 || true
  if [ "${1:-}" = down ]; then
    docker rm -f quomodo-e2e-host quomodo-e2e-db >/dev/null 2>&1 || true
    exit 0
  fi
  # Tagged by the Dockerfile's hash and built only when missing, so a run
  # doesn't ask Docker Hub for the base images each time.
  RUNNER_IMAGE="$RUNNER:$(shasum "$ROOT/scripts/e2e/runner.Dockerfile" | cut -c1-12)"
  docker image inspect "$RUNNER_IMAGE" >/dev/null 2>&1 \
    || docker build -q -t "$RUNNER_IMAGE" -f "$ROOT/scripts/e2e/runner.Dockerfile" "$ROOT/scripts/e2e" >/dev/null
  docker run -d --name "$RUNNER" --network host \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$ROOT:$ROOT" \
    -v quomodo-e2e-target:/target -v quomodo-e2e-cargo:/usr/local/cargo/registry \
    -e CARGO_TARGET_DIR=/target -e KEEP="${KEEP:-0}" -e SKIP_BUILD="${SKIP_BUILD:-0}" \
    -w "$ROOT" "$RUNNER_IMAGE" \
    bash -c 'scripts/e2e.sh; rc=$?; echo "e2e exit $rc"; [ "$KEEP" = 1 ] && [ $rc = 0 ] && exec sleep infinity; exit $rc' >/dev/null
  # Follow the run; with KEEP=1 the runner stays up after it.
  docker logs -f "$RUNNER" 2>&1 & LOGS=$!
  until docker logs "$RUNNER" 2>&1 | grep -q '^e2e exit ' || [ "$(docker inspect -f '{{.State.Running}}' "$RUNNER" 2>/dev/null)" != true ]; do sleep 5; done
  kill "$LOGS" 2>/dev/null || true
  rc=$(docker logs "$RUNNER" 2>&1 | sed -n 's/^e2e exit //p' | tail -1)
  [ "${KEEP:-0}" = 1 ] || docker rm -f "$RUNNER" >/dev/null 2>&1 || true
  exit "${rc:-1}"
fi
WORK=${WORK:-/tmp/quomodo-e2e}
BRIDGE_IP=${BRIDGE_IP:-$(docker network inspect bridge -f '{{(index .IPAM.Config 0).Gateway}}')}
CORE_PORT=${CORE_PORT:-9131}
GIT_PORT=${GIT_PORT:-8791}
HOOK_PORT=${HOOK_PORT:-8792}
DB_PORT=${DB_PORT:-27127}
HOST_NAME=quomodo-e2e-host
DB_NAME=quomodo-e2e-db
STACK=e2e
CORE_URL="https://$BRIDGE_IP:$CORE_PORT"

log() { printf '\n\033[1;34m== %s\033[0m\n' "$*"; }
fail() { printf '\n\033[1;31mFAIL: %s\033[0m\n' "$*"; exit 1; }
hexec() { docker exec "$HOST_NAME" "$@"; }

teardown() {
  [ -f "$WORK/core.pid" ] && kill "$(cat "$WORK/core.pid")" 2>/dev/null || true
  [ -f "$WORK/git.pid" ] && kill "$(cat "$WORK/git.pid")" 2>/dev/null || true
  [ -f "$WORK/hook.pid" ] && kill "$(cat "$WORK/hook.pid")" 2>/dev/null || true
  docker rm -f "$HOST_NAME" "$DB_NAME" >/dev/null 2>&1 || true
}
cleanup() {
  if [ "${KEEP:-0}" = "1" ]; then echo "KEEP=1: leaving $HOST_NAME, $DB_NAME, core (pid $(cat "$WORK/core.pid" 2>/dev/null || echo ?)) running"; return; fi
  teardown
}
if [ "${1:-}" = down ]; then teardown; exit 0; fi
trap cleanup EXIT

# Always start clean, even after a KEEP=1 run.
teardown
rm -rf "$WORK"; mkdir -p "$WORK"/{keys,repo-cache,syncs,actions,git,tls}

if [ "${SKIP_BUILD:-0}" != "1" ]; then
  log "build"
  (cd "$ROOT" && cargo build --release -p komodo_core -p komodo_periphery -q)
fi
AGENT_BIN="${CARGO_TARGET_DIR:-$ROOT/target}/release/quomodo-agent"
CORE_BIN="${CARGO_TARGET_DIR:-$ROOT/target}/release/quomodo"

log "database (FerretDB, sqlite)"
docker run -d --name "$DB_NAME" -p "127.0.0.1:$DB_PORT:27017" -e FERRETDB_HANDLER=sqlite ghcr.io/ferretdb/ferretdb:1 >/dev/null

log "git repo with a plain quadlet stack, served on $BRIDGE_IP:$GIT_PORT"
mkdir -p "$WORK/git/work/$STACK"
cat > "$WORK/git/work/$STACK/web.container" <<UNIT
[Unit]
Description=e2e web
[Container]
Image=docker.io/library/alpine:3.20
ContainerName=e2e-web
Volume=./motd.txt:/motd.txt:ro
Exec=sh -c 'while true; do cat /motd.txt; sleep 30; done'
[Service]
Restart=always
[Install]
WantedBy=multi-user.target
UNIT
cat > "$WORK/git/work/$STACK/worker.container" <<UNIT
[Container]
Image=docker.io/library/alpine:3.20
ContainerName=e2e-worker
Volume=e2e-data.volume:/data
Exec=sleep infinity
[Install]
WantedBy=multi-user.target
UNIT
printf '[Volume]\n' > "$WORK/git/work/$STACK/e2e-data.volume"
# A pod with one member: the pod takes the slice, the member joins it.
printf '[Pod]\nPodName=e2e-pod\n' > "$WORK/git/work/$STACK/e2e.pod"
cat > "$WORK/git/work/$STACK/podded.container" <<UNIT
[Container]
Image=docker.io/library/alpine:3.20
ContainerName=e2e-podded
Pod=e2e.pod
Exec=sleep infinity
[Install]
WantedBy=multi-user.target
UNIT
echo "hello v1" > "$WORK/git/work/$STACK/motd.txt"
# Step 11's rootless stack: a pod with a member, and a standalone container
# whose uid and gid 1000 are alice herself. Written for a root agent
# (multi-user.target); the rootless agent installs them for default.target.
mkdir -p "$WORK/git/work/rootless"
printf '[Pod]\nPodName=r-pod\n' > "$WORK/git/work/rootless/r.pod"
cat > "$WORK/git/work/rootless/r-member.container" <<UNIT
[Container]
Image=docker.io/library/alpine:3.20
ContainerName=r-member
Pod=r.pod
Exec=sleep infinity
[Install]
WantedBy=multi-user.target
UNIT
printf '[Network]\n' > "$WORK/git/work/rootless/r.network"
cat > "$WORK/git/work/rootless/r-solo.container" <<UNIT
[Container]
Image=docker.io/library/alpine:3.20
ContainerName=r-solo
Network=r.network
UserNS=auto:uidmapping=1000:0:1,gidmapping=1000:0:1
Exec=sh -c 'echo r-solo up; exec sleep infinity'
[Install]
WantedBy=multi-user.target
UNIT
# A second rootless stack that joins the first one's network. keep-id: it
# takes no slice, so the first stack's slice numbers stay as asserted.
mkdir -p "$WORK/git/work/rootless-joiner"
cat > "$WORK/git/work/rootless-joiner/joiner.container" <<UNIT
[Container]
Image=docker.io/library/alpine:3.20
ContainerName=r-joiner
Network=r.network
UserNS=keep-id
Exec=sleep infinity
[Install]
WantedBy=multi-user.target
UNIT
# For step 1c: a stack with a secret and no vault to read it from, so its
# deploy errors.
mkdir -p "$WORK/git/work/no-secret"
cat > "$WORK/git/work/no-secret/no-secret.container" <<UNIT
[Container]
Image=docker.io/library/alpine:3.20
Secret=[[E2E_MISSING]],type=env,target=MISSING
UNIT
# For step 1d: a committed symlink to a directory outside Core's clone.
mkdir -p "$WORK/stack-outside" && echo "untouched" > "$WORK/stack-outside/sentinel"
ln -s "$WORK/stack-outside" "$WORK/git/work/outside"
GIT="git -C $WORK/git/work -c user.email=e2e@test -c user.name=e2e"
$GIT init -q -b main && $GIT add -A && $GIT commit -qm "v1"
git clone -q --bare "$WORK/git/work" "$WORK/git/e2e.git" && git -C "$WORK/git/e2e.git" update-server-info
python3 -m http.server "$GIT_PORT" --bind "$BRIDGE_IP" --directory "$WORK/git" > "$WORK/git.log" 2>&1 & echo $! > "$WORK/git.pid"

log "throwaway CA and a Core certificate for $BRIDGE_IP"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 -subj "/CN=quomodo-e2e-ca" \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -keyout "$WORK/tls/ca.key" -out "$WORK/tls/ca.pem" 2>/dev/null
printf 'subjectAltName=IP:%s\nbasicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid\n' \
  "$BRIDGE_IP" > "$WORK/tls/ext.cnf"
# A new key and certificate, written beside the live pair and renamed over
# it, the way ACME clients and rsync replace files.
issue_core_cert() {
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$BRIDGE_IP" \
    -keyout "$WORK/tls/key.new" -out "$WORK/tls/core.csr" 2>/dev/null
  openssl x509 -req -in "$WORK/tls/core.csr" -CA "$WORK/tls/ca.pem" -CAkey "$WORK/tls/ca.key" -CAcreateserial \
    -days 1 -extfile "$WORK/tls/ext.cnf" -out "$WORK/tls/cert.new" 2>/dev/null
  mv "$WORK/tls/key.new" "$WORK/tls/key.pem"
  mv "$WORK/tls/cert.new" "$WORK/tls/cert.pem"
}
served_serial() {
  openssl s_client -connect "$BRIDGE_IP:$CORE_PORT" </dev/null 2>/dev/null | openssl x509 -noout -serial 2>/dev/null
}
issue_core_cert
CURL="curl -sf --cacert $WORK/tls/ca.pem"

log "core on $CORE_URL"
(
  export KOMODO_HOST="$CORE_URL" KOMODO_PORT="$CORE_PORT" KOMODO_BIND_IP="$BRIDGE_IP"
  export KOMODO_DATABASE_ADDRESS="127.0.0.1:$DB_PORT" KOMODO_DATABASE_USERNAME= KOMODO_DATABASE_PASSWORD=
  export KOMODO_JWT_SECRET=e2e_secret KOMODO_LOCAL_AUTH=true KOMODO_ENABLE_NEW_USERS=true
  export KOMODO_UI_PATH="$ROOT/ui/dist" KOMODO_PRIVATE_KEY="file:$WORK/keys/core.key"
  export KOMODO_REPO_DIRECTORY="$WORK/repo-cache" KOMODO_SYNC_DIRECTORY="$WORK/syncs" KOMODO_ACTION_DIRECTORY="$WORK/actions"
  export KOMODO_SSL_ENABLED=true KOMODO_SSL_KEY_FILE="$WORK/tls/key.pem" KOMODO_SSL_CERT_FILE="$WORK/tls/cert.pem"
  export KOMODO_SSL_RELOAD_INTERVAL=5-sec
  export KOMODO_LOGGING_LEVEL=info
  nohup "$CORE_BIN" > "$WORK/core.log" 2>&1 & echo $! > "$WORK/core.pid"
)
for i in $(seq 1 30); do $CURL "$CORE_URL/version" >/dev/null && break; sleep 1; done
$CURL "$CORE_URL/version" >/dev/null || { tail -20 "$WORK/core.log"; fail "core did not start"; }

log "api helper"
cat > "$WORK/api.py" <<PY
import json, os, ssl, sys, time, urllib.request
# E2E_SERVER / E2E_STACK / E2E_RUN_DIR point the helper at the rootless pair.
SERVER = os.environ.get("E2E_SERVER", "$HOST_NAME")
STACK = os.environ.get("E2E_STACK", "$STACK")
RUN_DIR = os.environ.get("E2E_RUN_DIR", "$STACK")
BASE = "$CORE_URL"
TLS = ssl.create_default_context(cafile="$WORK/tls/ca.pem")
def post(path, body, jwt=None):
    req = urllib.request.Request(BASE + path, data=json.dumps(body).encode(), headers={"content-type": "application/json", **({"authorization": "Bearer " + jwt} if jwt else {})})
    try:
        with urllib.request.urlopen(req, timeout=120, context=TLS) as r: return json.loads(r.read())
    except urllib.error.HTTPError as e:
        return {"error": e.read().decode()[:500], "http": e.code}
def jwt():
    for t in ("LoginLocalUser", "SignUpLocalUser"):
        r = post("/auth/login/" + t, {"username": "e2e", "password": "e2e-pass-123"})
        j = r.get("jwt") or (r.get("data") or {}).get("jwt")
        if j: return j
    raise SystemExit("login failed: %r" % r)
J = jwt()
def api(kind, typ, params): return post("/" + kind, {"type": typ, "params": params}, J)
def wait_update(uid):
    for _ in range(300):
        u = api("read", "GetUpdate", {"id": uid})
        if u.get("status") == "Complete": return u
        time.sleep(1)
    raise SystemExit("update %s did not complete; stages so far: %s"
                     % (uid, [l.get("stage") for l in u.get("logs") or []]))
def update_id(u): return u.get("id") or (u.get("_id") or {}).get("\$oid")
def execute(typ, params):
    # /execute returns the initial Update at once and runs the task in the background.
    # DeployStackIfChanged decides before it returns: with nothing to deploy it hands
    # back a finished Update that was never stored, so it has no id.
    u = api("execute", typ, params)
    if "error" in u: raise SystemExit("%s refused: %s" % (typ, u["error"]))
    uid = update_id(u)
    if uid: return wait_update(uid)
    if u.get("status") != "Complete": raise SystemExit("%s returned an unfinished Update with no id: %r" % (typ, u))
    return {**u, "noop": True}
cmd = sys.argv[1]
if cmd == "create-server":
    print(json.dumps(api("write", "CreateServer", {"name": SERVER, "config": {"enabled": True}, "public_key": sys.argv[2]})))
elif cmd == "rootless-user":
    s = [s for s in api("read", "ListServers", {}) if s["name"] == SERVER][0]
    print(s["info"].get("rootless_user") or "root")
elif cmd == "host-name":
    s = [s for s in api("read", "ListServers", {}) if s["name"] == SERVER][0]
    print(s["info"].get("host_name") or "")
elif cmd == "server-state":
    print(api("read", "GetServerState", {"server": SERVER}).get("status"))
elif cmd == "create-stack":
    print(json.dumps(api("write", "CreateStack", {"name": STACK, "config": {"server_id": SERVER, "git_provider": "$BRIDGE_IP:$GIT_PORT", "git_https": False, "repo": "e2e.git", "branch": "main", "run_directory": RUN_DIR}}))[:300])
elif cmd == "stack":
    s = api("read", "GetStack", {"stack": STACK}); i = s["info"]
    print(json.dumps({"latest_units": [u["file"] for u in i.get("latest_units", [])], "deployed_units": [u["file"] for u in (i.get("deployed_units") or [])], "deployed_hash": i.get("deployed_hash"), "contents_hash": i.get("deployed_contents_hash")}))
elif cmd == "state":
    print(api("read", "ListStacks", {"query": {"names": [STACK]}})[0]["info"]["state"])
elif cmd == "usage":
    # Waits for container usage to reach Core: every container and pod
    # unit has CPU and memory, a pod unit is running (its members are
    # matched by PodName), the stack has a total, the server an agent
    # total, a stats record lists the stack, and the stack's own history
    # (read by name) has it.
    st_id = api("read", "ListStacks", {"query": {"names": [STACK]}})[0]["id"]
    def full(u): return bool(u) and u.get("cpu_cores") is not None and (u.get("mem_bytes") or 0) > 0
    last = None
    for _ in range(60):
        svcs = [s for s in api("read", "ListStackServices", {"stack": STACK}) if s["unit"]["kind"] in ("container", "pod")]
        st = api("read", "ListStacks", {"query": {"names": [STACK]}})[0]["info"]
        sv = [s for s in api("read", "ListServers", {}) if s["name"] == SERVER][0]["info"]
        recs = api("read", "GetHistoricalServerStats", {"server": SERVER, "granularity": "15-sec"}).get("stats", [])
        rec = next((r for r in recs if any(x["id"] == st_id and x.get("mem_bytes") for x in r.get("stacks", []))), None)
        hist = api("read", "GetHistoricalStackStats", {"stacks": [STACK], "granularity": "15-sec"}).get("stats", [])
        hist_ok = any(x["id"] == st_id and x.get("mem_bytes") for r in hist for x in r["stacks"])
        last = {"services": [(s["service"], s["state"], s.get("usage")) for s in svcs], "stack": st.get("usage"), "server": sv.get("usage"), "recorded": bool(rec), "stack_history": hist_ok}
        if svcs and all(full(s.get("usage")) and s["state"].lower() == "running" for s in svcs) \
                and full(st.get("usage")) and full(sv.get("usage")) and rec and rec.get("containers") and hist_ok:
            print(json.dumps({"stack": st["usage"], "server": sv["usage"], "units": {s["service"]: s["usage"] for s in svcs}}))
            break
        time.sleep(3)
    else:
        raise SystemExit("container usage never complete: %s" % json.dumps(last))
elif cmd == "job-health":
    expected_job, expected_stack, expected_timer = sys.argv[2:5]
    last = None
    for _ in range(30):
        jobs = api("read", "ListStackServices", {"stack": STACK})
        job = next((s for s in jobs if s["service"] == "nightly.container"), {})
        state = api("read", "ListStacks", {"query": {"names": [STACK]}})[0]["info"]["state"]
        timers = job.get("systemd", {}).get("timers", [])
        last = {"job": job.get("state"), "stack": state, "timers": timers}
        if job.get("state") == expected_job and state == expected_stack.lower() and any(t["unit"] == "nightly.timer" and expected_timer in (t["active_state"], t["load_state"]) for t in timers):
            print(json.dumps(last))
            break
        time.sleep(2)
    else: raise SystemExit("unexpected one-shot health: %r" % last)
elif cmd == "services":
    print(json.dumps([(s["service"], s["state"]) for s in api("read", "ListStackServices", {"stack": STACK})]))
elif cmd in ("DeployStack", "DeployStackIfChanged", "DestroyStack", "RestartStack", "StopStack"):
    u = execute(cmd, {"stack": STACK, **({"services": []} if cmd in ("DeployStack", "RestartStack", "StopStack") else {})})
    print(json.dumps({"success": u["success"], "noop": u.get("noop", False), "stages": [(l["stage"], l["success"]) for l in u["logs"]]}))
    if not u["success"]:
        for l in u["logs"]:
            if not l["success"]: print("--", l["stage"], "\n", l["stdout"][-1500:], "\n", l["stderr"][-1500:])
        raise SystemExit(cmd + " failed")
elif cmd == "deploy-stage":
    # DeployStack, then print its stages and the text of the stage named.
    u = execute("DeployStack", {"stack": STACK, "services": []})
    print(json.dumps({"success": u["success"], "stages": [(l["stage"], l["success"]) for l in u["logs"]]}))
    for l in u["logs"]:
        if l["stage"] == sys.argv[2]: print(l["stdout"])
    if not u["success"]:
        for l in u["logs"]:
            if not l["success"]: print("--", l["stage"], "\n", l["stdout"][-1500:], "\n", l["stderr"][-1500:])
        raise SystemExit("DeployStack failed")
elif cmd == "no-cache":
    # DeployStack with no_cache, restricted to the services named after the
    # command; prints its stages, then the Rebuild Images text.
    u = execute("DeployStack", {"stack": STACK, "services": sys.argv[2:], "no_cache": True})
    print(json.dumps({"success": u["success"], "stages": [(l["stage"], l["success"]) for l in u["logs"]]}))
    for l in u["logs"]:
        if l["stage"] == "Rebuild Images": print(l["stdout"])
    if not u["success"]:
        for l in u["logs"]:
            if not l["success"]: print("--", l["stage"], "\n", l["stdout"][-1500:], "\n", l["stderr"][-1500:])
        raise SystemExit("DeployStack no_cache failed")
elif cmd == "busy-skip":
    # DeployStackIfChanged on a stack that is mid deploy reports it skipped
    # instead of queueing a second DeployStack.
    uid = update_id(api("execute", "DeployStack", {"stack": STACK, "services": []}))
    while not api("read", "GetStackActionState", {"stack": STACK}).get("deploying"):
        if api("read", "GetUpdate", {"id": uid}).get("status") == "Complete": raise SystemExit("deploy finished before it was seen running")
        time.sleep(0.05)
    u = api("execute", "DeployStackIfChanged", {"stack": STACK})
    stages = [l["stage"] for l in u.get("logs", [])]
    if update_id(u) or u.get("status") != "Complete" or stages != ["Deploy skipped"]: raise SystemExit("expected a finished skip, got %r" % u)
    if not wait_update(uid)["success"]: raise SystemExit("the running deploy failed")
    print(json.dumps({"skipped": True}))
elif cmd == "refresh":
    print(api("write", "RefreshStackCache", {"stack": STACK}))
elif cmd == "start-services":
    # What Run on a one-shot unit's page sends.
    u = execute("StartStack", {"stack": STACK, "services": sys.argv[2:]})
    if not u["success"]: raise SystemExit("StartStack failed")
    print(json.dumps({"success": True}))
elif cmd == "runs-and-exits":
    print(" ".join(sorted(s["service"] for s in api("read", "ListStackServices", {"stack": STACK}) if s["unit"].get("runs_and_exits"))))
elif cmd == "deploy-services":
    u = execute("DeployStack", {"stack": STACK, "services": sys.argv[2:]})
    print(json.dumps({"success": u["success"], "stages": [(l["stage"], l["success"]) for l in u["logs"]]}))
    if not u["success"]: raise SystemExit("DeployStack failed")
elif cmd == "prune-images":
    u = execute("PruneImages", {"server": SERVER})
    for l in u["logs"]: print(l["stdout"], l["stderr"], sep="\n")
    if not u["success"]: raise SystemExit("PruneImages failed")
elif cmd == "create-alerter":
    r = api("write", "CreateAlerter", {"name": "e2e-hook", "config": {"enabled": True, "endpoint": {"type": "Custom", "params": {"url": sys.argv[2]}}}})
    if "error" in r: raise SystemExit("CreateAlerter failed: %s" % r["error"])
    print(r["name"])
elif cmd == "sync-alerter":
    contents = '[[alerter]]\nname = "e2e-synced"\n[alerter.config]\nendpoint.type = "Custom"\nendpoint.params.url = "http://127.0.0.1:9/never"\n'
    r = api("write", "CreateResourceSync", {"name": "e2e-sync", "config": {"file_contents": contents}})
    if "error" in r: raise SystemExit("CreateResourceSync failed: %s" % r["error"])
    u = api("execute", "RunSync", {"sync": "e2e-sync"})
    if "error" in u: raise SystemExit("RunSync refused: %s" % u["error"])
    u = wait_update(u.get("id") or u["_id"]["\$oid"])
    if not u["success"]: raise SystemExit("RunSync failed: %s" % [l["stderr"][-500:] for l in u["logs"]])
    a = api("read", "GetAlerter", {"alerter": "e2e-synced"})
    if "error" in a: raise SystemExit("the synced Alerter was not created: %s" % a["error"])
    print(a["name"], a["config"]["endpoint"]["type"])
elif cmd == "sync-restricted":
    # A RunSync restricted to one resource doesn't deploy a deploy = true
    # Stack outside the restriction.
    contents = '[[alerter]]\nname = "e2e-picked"\n[alerter.config]\nendpoint.type = "Custom"\nendpoint.params.url = "http://127.0.0.1:9/never"\n\n[[stack]]\nname = "e2e-unpicked"\ndeploy = true\n[stack.config]\nserver_id = "%s"\n' % SERVER
    r = api("write", "CreateResourceSync", {"name": "e2e-restricted", "config": {"file_contents": contents}})
    if "error" in r: raise SystemExit("CreateResourceSync failed: %s" % r["error"])
    u = api("execute", "RunSync", {"sync": "e2e-restricted", "resource_type": "Alerter", "resources": ["e2e-picked"]})
    if "error" in u: raise SystemExit("RunSync refused: %s" % u["error"])
    u = wait_update(u.get("id") or u["_id"]["\$oid"])
    if not u["success"]: raise SystemExit("RunSync failed: %s" % [l["stderr"][-500:] for l in u["logs"]])
    if "error" in api("read", "GetAlerter", {"alerter": "e2e-picked"}): raise SystemExit("the picked Alerter was not created")
    deploys = [l["stdout"] for l in u["logs"] if l["stage"] == "Sync Deploy"]
    if deploys: raise SystemExit("a restricted RunSync deployed outside its restriction: %s" % deploys)
    if "error" not in api("read", "GetStack", {"stack": "e2e-unpicked"}): raise SystemExit("the unpicked Stack was created")
    print("only e2e-picked synced")
elif cmd == "sync-failed-deploy":
    # A deploy that errors in a RunSync closes its own Update as failed. The
    # RunSync still succeeds, with the failure in its log.
    contents = '[[stack]]\nname = "e2e-no-secret"\ndeploy = true\n[stack.config]\nserver_id = "%s"\ngit_provider = "$BRIDGE_IP:$GIT_PORT"\ngit_https = false\nrepo = "e2e.git"\nbranch = "main"\nrun_directory = "no-secret"\nsecrets_collection = "e2e-none"\n' % SERVER
    error = "Failed to resolve secrets from collection 'e2e-none'"
    r = api("write", "CreateResourceSync", {"name": "e2e-failed-deploy", "config": {"file_contents": contents}})
    if "error" in r: raise SystemExit("CreateResourceSync failed: %s" % r["error"])
    u = execute("RunSync", {"sync": "e2e-failed-deploy"})
    if not u["success"]: raise SystemExit("RunSync failed: %s" % [l["stderr"][-500:] for l in u["logs"]])
    line = "".join(l["stdout"] for l in u["logs"] if l["stage"] == "Sync Deploy")
    if "FAILURE" not in line or error not in line: raise SystemExit("the RunSync log does not show the failed deploy: %r" % line)
    st_id = update_id(api("read", "GetStack", {"stack": "e2e-no-secret"}))
    ups = api("read", "ListUpdates", {"query": {"target.type": "Stack", "target.id": st_id, "operation": "DeployStack"}})["updates"]
    if len(ups) != 1: raise SystemExit("expected one DeployStack Update, got %r" % ups)
    # The RunSync waited for the deploy, so its Update is already closed.
    d = api("read", "GetUpdate", {"id": ups[0]["id"]})
    errors = "".join(l["stderr"] for l in d["logs"] if not l["success"])
    if d["status"] != "Complete" or d["success"] or error not in errors: raise SystemExit("the DeployStack Update is %s, success %s, errors %r" % (d["status"], d["success"], errors))
    r = api("write", "DeleteStack", {"id": st_id})
    if "error" in r: raise SystemExit("DeleteStack failed: %s" % r["error"])
    print("RunSync succeeded, DeployStack Complete and failed")
elif cmd == "create-failing-action":
    # Runs every second, and errors on its arguments before it starts.
    r = api("write", "CreateAction", {"name": "e2e-failing", "config": {"schedule_format": "Cron", "schedule": "* * * * * *", "schedule_alert": False, "arguments_format": "json", "arguments": "{"}})
    if "error" in r: raise SystemExit("CreateAction failed: %s" % r["error"])
elif cmd == "failed-update":
    # Waits for a run nobody holds the Update of, checks that Update is closed
    # as failed with the error in it, then deletes the resource.
    typ, name, operation, error = sys.argv[2:6]
    rid = update_id(api("read", "Get" + typ, {typ.lower(): name}))
    d = {}
    for _ in range(20):
        ups = api("read", "ListUpdates", {"query": {"target.type": typ, "target.id": rid, "operation": operation}})["updates"]
        # The oldest: a schedule may have just started another.
        if ups: d = api("read", "GetUpdate", {"id": ups[-1]["id"]})
        if d.get("status") == "Complete": break
        time.sleep(1)
    errors = "".join(l["stderr"] for l in d.get("logs", []) if not l["success"])
    if d.get("status") != "Complete" or d["success"] or error not in errors: raise SystemExit("the %s Update is %s, success %s, errors %r" % (operation, d.get("status"), d.get("success"), errors))
    r = api("write", "Delete" + typ, {"id": rid})
    if "error" in r: raise SystemExit("Delete%s failed: %s" % (typ, r["error"]))
    print("%s Complete and failed" % operation)
elif cmd == "sync-signed":
    # RunSync with deploy = true on the Stack as it is, or as E2E_COPY is, and
    # any config given; prints what it deployed.
    config = {k: v for k, v in api("read", "GetStack", {"stack": os.environ.get("E2E_COPY", STACK)})["config"].items()
              if k in ("git_provider", "git_https", "repo", "branch", "run_directory", "webhook_secret")}
    if sys.argv[2:]: config.update(json.loads(sys.argv[2]))
    contents = '[[stack]]\nname = "%s"\ndeploy = true\n[stack.config]\nserver_id = "%s"\n' % (STACK, SERVER)
    contents += "".join("%s = %s\n" % (k, json.dumps(v)) for k, v in config.items())
    r = api("write", "CreateResourceSync", {"name": STACK + "-sync", "config": {"file_contents": contents}})
    if "already exists" in r.get("error", ""): r = api("write", "UpdateResourceSync", {"id": STACK + "-sync", "config": {"file_contents": contents}})
    if "error" in r: raise SystemExit("saving the ResourceSync failed: %s" % r["error"])
    u = execute("RunSync", {"sync": STACK + "-sync"})
    if not u["success"]: raise SystemExit("RunSync failed: %s" % [l["stderr"] for l in u["logs"]])
    print("\n".join(l["stdout"] for l in u["logs"] if l["stage"] == "Sync Deploy") or "nothing to deploy")
elif cmd == "sync-paths":
    # A files on host sync may only write inside its own directory.
    root, outside = "$WORK/syncs/e2e-host-sync", "$WORK/sync-outside"
    os.makedirs(root, exist_ok=True); os.makedirs(outside, exist_ok=True)
    with open(outside + "/target.toml", "w") as f: f.write("# untouched\n")
    os.symlink(outside + "/target.toml", root + "/link.toml")
    os.symlink(outside, root + "/linkdir")
    os.symlink(".", root + "/loop")
    r = api("write", "CreateResourceSync", {"name": "e2e-host-sync", "config": {"files_on_host": True, "resource_path": ["."]}})
    if "error" in r: raise SystemExit("CreateResourceSync failed: %s" % r["error"])
    def write(rp, fp): return api("write", "WriteSyncFileContents", {"sync": "e2e-host-sync", "resource_path": rp, "file_path": fp, "contents": "# e2e\n"})
    for rp, fp in [(".", "../../sync-outside/dotdot.toml"), (".", "link.toml"), ("linkdir", "new.toml")]:
        u = write(rp, fp)
        if "error" not in u and u.get("success"): raise SystemExit("write to %s / %s escaped the sync directory" % (rp, fp))
    # A leading / means the sync root.
    u = write(outside, "abs.toml")
    if "error" in u or not u.get("success"): raise SystemExit("write to an absolute path failed: %s" % u)
    if not os.path.isfile(root + outside + "/abs.toml"): raise SystemExit("abs.toml is not under the sync root")
    if sorted(os.listdir(outside)) != ["target.toml"] or open(outside + "/target.toml").read() != "# untouched\n":
        raise SystemExit("a file outside the sync directory changed: %s" % os.listdir(outside))
    u = write(".", "ok.toml")
    if "error" in u or not u.get("success"): raise SystemExit("write inside the sync failed: %s" % u)
    if open(root + "/ok.toml").read() != "# e2e\n": raise SystemExit("ok.toml was not written")
    info = api("read", "GetResourceSync", {"sync": "e2e-host-sync"})["info"]
    if any("untouched" in f["contents"] for f in info["remote_contents"]): raise SystemExit("Core read a file outside the sync directory")
    reads = [f["path"] for f in info["remote_contents"]].count("ok.toml")
    if reads != 1: raise SystemExit("the loop symlink made Core read ok.toml %d times" % reads)
    print("3 escapes refused, ok.toml written and read once")
elif cmd == "stack-paths":
    # A Stack may only read inside its own clone.
    def info(name, **config):
        base = {"server_id": SERVER, "git_provider": "$BRIDGE_IP:$GIT_PORT", "git_https": False, "repo": "e2e.git", "branch": "main"}
        r = api("write", "CreateStack", {"name": name, "config": {**base, **config}})
        if "error" in r: raise SystemExit("CreateStack %s failed: %s" % (config, r["error"]))
        i = api("read", "GetStack", {"stack": name})["info"]
        r = api("write", "DeleteStack", {"id": name})
        if "error" in r: raise SystemExit("DeleteStack %s failed: %s" % (config, r["error"]))
        return i
    files = lambda i: [f["path"] for f in i.get("remote_contents") or []]
    # The root holds step 1c's secret, which needs a collection to be named.
    root = info("e2e-path-root", run_directory="/", secrets_collection="e2e-none")
    if "$STACK/web.container" not in files(root) or root.get("remote_errors"):
        raise SystemExit("run_directory / did not read the repo root: %s %s" % (files(root)[:20], root.get("remote_errors")))
    for d in ["..", "../../../..", ".git", "outside"]:
        i = info("e2e-path-out", run_directory=d)
        if files(i) or not i.get("remote_errors"): raise SystemExit("run_directory %s was read: %s" % (d, files(i)[:20]))
    victim = "$WORK/stack-outside"
    i = info("e2e-path-commit", commit=victim)
    if os.listdir(victim) != ["sentinel"] or open(victim + "/sentinel").read() != "untouched\n": raise SystemExit("commit %s was cloned into: %s" % (victim, os.listdir(victim)))
    if files(i): raise SystemExit("a commit that does not exist was read: %s" % files(i)[:20])
    print("/ read the repo root, 4 run directories and an absolute commit refused")
elif cmd == "try":
    # Any execution, printed whether it worked or not.
    u = api("execute", sys.argv[2], json.loads(sys.argv[3]))
    if "error" not in u and update_id(u): u = wait_update(update_id(u))
    print("success:", u.get("success", False))
    for l in u.get("logs", []): print("[%s]" % l["stage"], l["stdout"], l["stderr"], sep="\n")
    if "error" in u: print(u["error"])
elif cmd == "idle":
    # Waits for whatever runs on the Stack to end.
    for _ in range(60):
        if not any(api("read", "GetStackActionState", {"stack": STACK}).values()): break
        time.sleep(1)
    else: raise SystemExit("the stack is still busy")
elif cmd == "awaiting":
    api("write", "RefreshStackCache", {"stack": STACK})
    print(api("read", "ListStacks", {"query": {"names": [STACK]}})[0]["info"].get("awaiting_signature") or "no")
elif cmd == "signed-deploys":
    print(api("read", "GetPeripheryInformation", {"server": SERVER}).get("signed_deploys"))
elif cmd == "update-stack":
    r = api("write", "UpdateStack", {"id": STACK, "config": json.loads(sys.argv[2])})
    if "error" in r: raise SystemExit("UpdateStack failed: %s" % r["error"])
elif cmd == "create-repo":
    r = api("write", "CreateRepo", {"name": "e2e-repo", "config": {"server_id": SERVER, "git_provider": "$BRIDGE_IP:$GIT_PORT", "git_https": False, "repo": "e2e.git", "branch": "main"}})
    if "error" in r: raise SystemExit("CreateRepo failed: %s" % r["error"])
elif cmd == "create-git-account":
    r = api("write", "CreateGitProviderAccount", {"account": {"domain": "$BRIDGE_IP:$GIT_PORT", "https": False, "username": "e2e-account", "token": "unused"}})
    if "error" in r: raise SystemExit("CreateGitProviderAccount failed: %s" % r["error"])
elif cmd == "create-procedure":
    r = api("write", "CreateProcedure", {"name": "e2e-signed-procedure", "config": {"webhook_secret": "e2e-hook-secret", "stages": [
        {"name": "deploy", "enabled": True, "executions": [{"enabled": True, "execution": {"type": "BatchDeployStackIfChanged", "params": {"pattern": STACK}}}]}]}})
    if "error" in r: raise SystemExit("CreateProcedure failed: %s" % r["error"])
elif cmd == "procedure-runs":
    print(api("read", "ListUpdates", {"query": {"operation": "RunProcedure"}})["updates"].__len__())
elif cmd == "push-hook":
    # What a git server sends Core when the ref named is pushed.
    import hashlib, hmac
    body = json.dumps({"ref": sys.argv[2]}).encode()
    sig = "sha256=" + hmac.new(b"e2e-hook-secret", body, hashlib.sha256).hexdigest()
    if sys.argv[3:4] == ["procedure"]:
        url = BASE + "/listener/github/procedure/%s/%s" % (api("read", "GetProcedure", {"procedure": "e2e-signed-procedure"})["_id"]["\$oid"], sys.argv[4])
    else:
        url = BASE + "/listener/github/stack/%s/deploy" % api("read", "GetStack", {"stack": STACK})["_id"]["\$oid"]
    urllib.request.urlopen(urllib.request.Request(url, data=body, headers={"x-hub-signature-256": sig}), timeout=30, context=TLS)
elif cmd == "test-alerter":
    u = api("execute", "TestAlerter", {"alerter": "e2e-hook"})
    if "error" in u: raise SystemExit("TestAlerter refused: %s" % u["error"])
    u = wait_update(u.get("id") or u["_id"]["\$oid"])
    print(json.dumps({"success": u["success"]}))
PY
API="python3 $WORK/api.py"

log "agent host container (systemd + podman)"
docker build -q -t quomodo-agent-host -f "$ROOT/scripts/e2e/agent-host.Dockerfile" "$ROOT/scripts/e2e" >/dev/null
docker run -d --name "$HOST_NAME" --privileged --cgroupns=private --tmpfs /run --tmpfs /tmp quomodo-agent-host >/dev/null
sleep 4
docker cp "$AGENT_BIN" "$HOST_NAME:/usr/local/bin/quomodo-agent"
# With a mode: some docker VMs run containers with umask 0, and the agent
# refuses a signed deploys policy in a directory others can write to.
hexec install -d -m 755 /etc/quomodo /etc/quomodo/keys /var/lib/quomodo
docker cp "$WORK/tls/ca.pem" "$HOST_NAME:/etc/quomodo/ca.pem"

log "0. the agent refuses ws://"
hexec sh -c "printf 'core_addresses = [\"ws://$BRIDGE_IP:$CORE_PORT\"]\nconnect_as = \"$HOST_NAME\"\n' > /tmp/ws.toml"
if WS_OUT=$(hexec timeout 10 /usr/local/bin/quomodo-agent --config-path /tmp/ws.toml 2>&1); then
  fail "agent started with a ws:// Core address"
fi
echo "$WS_OUT" | grep -q "only connects to Core over wss://" || { echo "$WS_OUT" | tail -5; fail "agent did not say why it refused ws://"; }
echo "refused: $(echo "$WS_OUT" | grep -o "'ws://[^']*' is not encrypted")"
hexec sh -c "cat > /etc/quomodo/config.toml <<CFG
core_addresses = [\"wss://$BRIDGE_IP:$CORE_PORT\"]
core_tls_ca_file = \"/etc/quomodo/ca.pem\"
connect_as = \"$HOST_NAME\"
logging.level = \"info\"
CFG"
hexec sh -c 'cat > /etc/systemd/system/quomodo-agent.service <<UNIT
[Unit]
Description=Quomodo agent
After=network-online.target
[Service]
ExecStart=/usr/local/bin/quomodo-agent --config-path /etc/quomodo/config.toml
Restart=always
RestartSec=2
[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload && systemctl enable --now quomodo-agent'
# The agent generates its key file on first start; public-key reads it back.
PUBKEY=$(hexec /usr/local/bin/quomodo-agent --config-path /etc/quomodo/config.toml public-key)
[ -n "$PUBKEY" ] || fail "no public key"

log "1. server connects"
$API create-server "$PUBKEY" | head -c 200; echo
for i in $(seq 1 30); do [ "$($API server-state)" = "Ok" ] && break; sleep 1; done
[ "$($API server-state)" = "Ok" ] || { hexec journalctl -u quomodo-agent --no-pager | tail -20; fail "server never reached Ok"; }
echo "server Ok"

log "1b. a renewed certificate is served without a restart"
SERIAL_BEFORE=$(served_serial); CORE_PID=$(cat "$WORK/core.pid")
[ -n "$SERIAL_BEFORE" ] || fail "could not read the served certificate"
sleep 1; issue_core_cert
for i in $(seq 1 30); do [ "$(served_serial)" != "$SERIAL_BEFORE" ] && break; sleep 1; done
SERIAL_AFTER=$(served_serial)
[ "$SERIAL_AFTER" != "$SERIAL_BEFORE" ] || { tail -20 "$WORK/core.log"; fail "Core still serves $SERIAL_BEFORE"; }
kill -0 "$CORE_PID" 2>/dev/null || fail "Core restarted"
grep -q "Reloaded TLS certificate" "$WORK/core.log" || fail "Core did not log the reload"
[ "$($API server-state)" = "Ok" ] || fail "the connected agent dropped on reload"
RESTART_AT=$(hexec date +%s)
hexec systemctl restart quomodo-agent
relogged() { hexec journalctl -u quomodo-agent --no-pager --since "@$RESTART_AT" | grep -q "Logged in to Core"; }
for i in $(seq 1 30); do relogged && break; sleep 1; done
relogged || { hexec journalctl -u quomodo-agent --no-pager | tail -20; fail "agent did not reconnect on the new certificate"; }
[ "$($API server-state)" = "Ok" ] || fail "server not Ok after the agent reconnected"
echo "served $SERIAL_BEFORE then $SERIAL_AFTER, same Core pid $CORE_PID, agent reconnected"

log "1c. alerters: a Custom webhook gets test, unreachable and resolved alerts"
# A webhook that appends every POST body, one per line.
cat > "$WORK/hook.py" <<'HOOK'
import http.server, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        with open(sys.argv[2], "ab") as f: f.write(body.replace(b"\n", b" ") + b"\n")
        self.send_response(200); self.end_headers()
    def log_message(self, *a): pass
http.server.HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
HOOK
: > "$WORK/hook.jsonl"
python3 "$WORK/hook.py" "$HOOK_PORT" "$WORK/hook.jsonl" > "$WORK/hook.log" 2>&1 & echo $! > "$WORK/hook.pid"
sleep 1
$API create-alerter "http://127.0.0.1:$HOOK_PORT/hook"
$API test-alerter
hooked() { python3 -c "import json,sys; sys.exit(0 if any(all(eval(c, {}, {'a': json.loads(l)}) for c in sys.argv[1:]) for l in open('$WORK/hook.jsonl') if l.strip()) else 1)" "$@"; }
for i in $(seq 1 15); do hooked "a['data']['type']=='Test'" && break; sleep 1; done
hooked "a['data']['type']=='Test'" || { cat "$WORK/hook.jsonl"; tail -20 "$WORK/core.log"; fail "the webhook never got the test alert"; }
hexec systemctl stop quomodo-agent
for i in $(seq 1 90); do hooked "a['data']['type']=='ServerUnreachable'" "a['level']=='CRITICAL'" && break; sleep 1; done
hooked "a['data']['type']=='ServerUnreachable'" "a['level']=='CRITICAL'" || { cat "$WORK/hook.jsonl"; tail -20 "$WORK/core.log"; fail "no ServerUnreachable alert reached the webhook"; }
hexec systemctl start quomodo-agent
for i in $(seq 1 90); do hooked "a['data']['type']=='ServerUnreachable'" "a['level']=='OK'" && break; sleep 1; done
hooked "a['data']['type']=='ServerUnreachable'" "a['level']=='OK'" || { cat "$WORK/hook.jsonl"; fail "the resolved ServerUnreachable alert never reached the webhook"; }
for i in $(seq 1 30); do [ "$($API server-state)" = "Ok" ] && break; sleep 1; done
[ "$($API server-state)" = "Ok" ] || fail "server not Ok after the agent came back"
SYNCED=$($API sync-alerter 2>&1) || fail "$SYNCED"
echo "synced alerter: $SYNCED"
SYNC_RESTRICTED=$($API sync-restricted 2>&1) || fail "$SYNC_RESTRICTED"
echo "restricted sync: $SYNC_RESTRICTED"
SYNC_FAILED=$($API sync-failed-deploy 2>&1) || fail "$SYNC_FAILED"
echo "sync with a failed deploy: $SYNC_FAILED"
HOOK_API="env E2E_STACK=e2e-failing E2E_RUN_DIR=no-secret $API"
$HOOK_API create-stack >/dev/null
$HOOK_API update-stack '{"secrets_collection": "e2e-none", "webhook_secret": "e2e-hook-secret", "webhook_force_deploy": true}'
$HOOK_API push-hook refs/heads/main
HOOK_FAILED=$($API failed-update Stack e2e-failing DeployStack "Failed to resolve secrets from collection 'e2e-none'" 2>&1) || fail "$HOOK_FAILED"
echo "push webhook with a failed deploy: $HOOK_FAILED"
$API create-failing-action
SCHEDULE_FAILED=$($API failed-update Action e2e-failing RunAction "Failed to parse default Action arguments" 2>&1) || fail "$SCHEDULE_FAILED"
echo "scheduled Action that errors: $SCHEDULE_FAILED"
SYNC_PATHS=$($API sync-paths 2>&1) || fail "$SYNC_PATHS"
echo "sync paths: $SYNC_PATHS"
STACK_PATHS=$($API stack-paths 2>&1) || fail "$STACK_PATHS"
echo "stack paths: $STACK_PATHS"
echo "webhook got: $(python3 -c "import json; print(', '.join(json.loads(l)['data']['type']+'/'+json.loads(l)['level'] for l in open('$WORK/hook.jsonl') if l.strip()))")"

log "2. deploy"
$API create-stack; echo
$API stack
$API DeployStack
hexec systemctl is-active web.service worker.service e2e-pod.service podded.service || { hexec journalctl -u web.service -u worker.service -u e2e-pod.service -u podded.service --no-pager | tail -30; fail "units not active"; }
hexec podman ps --format '{{.Names}} {{.Status}}'
hexec test -f /etc/containers/systemd/$STACK/web.container || fail "unit file not installed"
hexec test -f /etc/containers/systemd/$STACK/motd.txt || fail "config file not installed"
# Slices come off the top of containers:2147483647:2147483648 (minus the top
# one), 65536 wide, in unit file order: e2e.pod, web.container, worker.container.
uidmap() { hexec podman inspect -f '{{index .HostConfig.IDMappings.UIDMap 0}}' "$1"; }
SLICE0=4294836223; SLICE1=$((SLICE0 - 65536)); SLICE2=$((SLICE1 - 65536))
hexec grep -q "^UIDMap=0:$SLICE0:65536$" /etc/containers/systemd/$STACK/e2e.pod || { hexec cat /etc/containers/systemd/$STACK/e2e.pod; fail "pod did not get slice 0"; }
hexec grep -q "^GIDMap=0:$SLICE0:65536$" /etc/containers/systemd/$STACK/e2e.pod || fail "pod did not get a gid map"
hexec grep -q "^UserNS=$" /etc/containers/systemd/$STACK/podded.container || { hexec cat /etc/containers/systemd/$STACK/podded.container; fail "pod member did not get UserNS="; }
[ "$(hexec grep -c 'UIDMap\|GIDMap' /etc/containers/systemd/$STACK/podded.container)" = 0 ] || fail "pod member got a map of its own"
[ "$(uidmap e2e-web)" = "0:$SLICE1:65536" ] || fail "web runs on $(uidmap e2e-web), expected 0:$SLICE1:65536"
[ "$(uidmap e2e-worker)" = "0:$SLICE2:65536" ] || fail "worker runs on $(uidmap e2e-worker), expected 0:$SLICE2:65536"
[ "$(uidmap e2e-podded)" = "0:$SLICE0:65536" ] || fail "pod member runs on $(uidmap e2e-podded), expected the pod's 0:$SLICE0:65536"
hexec grep -q '"e2e/web.container": 1' /var/lib/quomodo/idmap.json || { hexec cat /var/lib/quomodo/idmap.json; fail "slice table not recorded"; }
echo "slices: pod $SLICE0, web $SLICE1, worker $SLICE2, member shares the pod's"
$API stack; sleep 12
[ "$($API state)" = "running" ] || fail "stack state is $($API state), expected running"
$API services
$API usage || fail "no container usage for the rootful stack"

log "3. no change is a no-op"
WEB_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-web)
$API DeployStackIfChanged | grep -q '"noop": true' || fail "expected no DeployStack update when nothing changed"
[ "$(hexec podman inspect -f '{{.Id}}' e2e-web)" = "$WEB_ID_BEFORE" ] || fail "web was recreated with no change"
echo "short-circuited, containers untouched"
$API busy-skip || fail "DeployStackIfChanged during a deploy did not report it skipped"

log "4. a changed unit redeploys only that unit"
WEB_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-web); WORKER_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-worker)
sed -i 's/sleep 30/sleep 20/' "$WORK/git/work/$STACK/web.container"
$GIT commit -qam "v2 web" && git -C "$WORK/git/e2e.git" fetch -q "$WORK/git/work" main:main && git -C "$WORK/git/e2e.git" update-server-info
$API DeployStackIfChanged
[ "$(hexec podman inspect -f '{{.Id}}' e2e-web)" != "$WEB_ID_BEFORE" ] || fail "web was not recreated"
[ "$(hexec podman inspect -f '{{.Id}}' e2e-worker)" = "$WORKER_ID_BEFORE" ] || fail "worker was recreated but its file did not change"
[ "$(uidmap e2e-web)" = "0:$SLICE1:65536" ] || fail "web moved to $(uidmap e2e-web) on redeploy"
echo "only web restarted, same slice"

log "5. a changed mounted config restarts the mounting unit"
WEB_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-web)
echo "hello v3" > "$WORK/git/work/$STACK/motd.txt"
$GIT commit -qam "v3 motd" && git -C "$WORK/git/e2e.git" fetch -q "$WORK/git/work" main:main && git -C "$WORK/git/e2e.git" update-server-info
$API DeployStackIfChanged
[ "$(hexec podman inspect -f '{{.Id}}' e2e-web)" != "$WEB_ID_BEFORE" ] || fail "web was not restarted after its motd changed"
hexec podman exec e2e-web cat /motd.txt | grep -q "hello v3" || fail "container does not see the new motd"
echo "web restarted with the new file"

publish() {
  $GIT add -A && $GIT commit -qm "$1" && git -C "$WORK/git/e2e.git" fetch -q "$WORK/git/work" main:main && git -C "$WORK/git/e2e.git" update-server-info
}
installed_sha() { hexec sha256sum "/etc/containers/systemd/$STACK/$1" | cut -d' ' -f1; }
local_sha() { sha256sum "$WORK/git/work/$STACK/$1" | cut -d' ' -f1; }

log "6. a .build unit with a binary asset, a large file and an executable"
mkdir -p "$WORK/git/work/$STACK/app"
cat > "$WORK/git/work/$STACK/app.build" <<UNIT
[Build]
ImageTag=localhost/e2e-app
SetWorkingDirectory=app
File=app/Containerfile
UNIT
cat > "$WORK/git/work/$STACK/app.container" <<UNIT
[Container]
Image=app.build
ContainerName=e2e-app
[Install]
WantedBy=multi-user.target
UNIT
cat > "$WORK/git/work/$STACK/app/Containerfile" <<'CF'
FROM docker.io/library/alpine:3.20
COPY . /app
CMD ["/app/entry.sh"]
CF
printf '#!/bin/sh\nexec sleep infinity\n' > "$WORK/git/work/$STACK/app/entry.sh"
chmod +x "$WORK/git/work/$STACK/app/entry.sh"
echo v1 > "$WORK/git/work/$STACK/app/version"
printf '*.md\n' > "$WORK/git/work/$STACK/app/.containerignore"
echo "notes v1" > "$WORK/git/work/$STACK/app/README.md"
python3 -c 'import sys; sys.stdout.buffer.write(bytes(range(256)) * 8)' > "$WORK/git/work/$STACK/app/logo.png"
head -c 1100000 /dev/urandom > "$WORK/git/work/$STACK/app/big.bin"
publish "v4 app"
WEB_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-web)
$API DeployStackIfChanged
hexec systemctl is-active app.service || { hexec journalctl -u app-build.service -u app.service --no-pager | tail -30; fail "app not active"; }
for f in app/logo.png app/big.bin; do
  [ "$(installed_sha $f)" = "$(local_sha $f)" ] || fail "$f was not installed byte for byte"
done
hexec test -x "/etc/containers/systemd/$STACK/app/entry.sh" || fail "entry.sh lost its executable bit"
[ "$(hexec podman exec e2e-app cat /app/version)" = "v1" ] || fail "image was not built from the context"
[ "$(hexec podman exec e2e-app sha256sum /app/logo.png | cut -d' ' -f1)" = "$(local_sha app/logo.png)" ] || fail "image has the wrong logo.png"
[ "$(hexec podman inspect -f '{{.Id}}' e2e-web)" = "$WEB_ID_BEFORE" ] || fail "web was recreated by an unrelated change"
$API DeployStackIfChanged | grep -q '"noop": true' || fail "expected a no-op: Core and agent hashes disagree once blobs are involved"
echo "built, installed, and the next deploy short-circuited"

log "7. a changed text file in the build context rebuilds"
APP_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-app)
echo v2 > "$WORK/git/work/$STACK/app/version"
publish "v5 version"
$API DeployStackIfChanged
[ "$(hexec podman inspect -f '{{.Id}}' e2e-app)" != "$APP_ID_BEFORE" ] || fail "app was not recreated"
[ "$(hexec podman exec e2e-app cat /app/version)" = "v2" ] || fail "app was not rebuilt"
[ "$(hexec podman inspect -f '{{.Id}}' e2e-web)" = "$WEB_ID_BEFORE" ] || fail "web was recreated by a build context change"
echo "rebuilt, web untouched"

log "8. a changed binary file in the build context rebuilds"
APP_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-app)
python3 -c 'import sys; sys.stdout.buffer.write(bytes(range(255, -1, -1)) * 8)' > "$WORK/git/work/$STACK/app/logo.png"
publish "v6 logo"
$API DeployStackIfChanged
[ "$(installed_sha app/logo.png)" = "$(local_sha app/logo.png)" ] || fail "new logo.png was not installed"
[ "$(hexec podman inspect -f '{{.Id}}' e2e-app)" != "$APP_ID_BEFORE" ] || fail "app was not recreated"
[ "$(hexec podman exec e2e-app sha256sum /app/logo.png | cut -d' ' -f1)" = "$(local_sha app/logo.png)" ] || fail "image has the old logo.png"
echo "rebuilt with the new binary"

log "9. a changed file the .containerignore excludes does not rebuild"
APP_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-app)
echo "notes v2" > "$WORK/git/work/$STACK/app/README.md"
publish "v7 readme"
$API DeployStackIfChanged
[ "$(hexec podman inspect -f '{{.Id}}' e2e-app)" = "$APP_ID_BEFORE" ] || fail "app was rebuilt for an ignored file"
hexec podman exec e2e-app test ! -e /app/README.md || fail "README.md is in the image despite .containerignore"
echo "app untouched"

log "9e. a commit that only changes executable bits restarts the units reading the files"
ids() { hexec podman inspect -f '{{.Id}}' "$@"; }
WEB_ID_BEFORE=$(ids e2e-web); APP_ID_BEFORE=$(ids e2e-app); WORKER_ID_BEFORE=$(ids e2e-worker)
hexec podman exec e2e-app test ! -x /app/version || fail "version is executable already"
chmod +x "$WORK/git/work/$STACK/motd.txt" "$WORK/git/work/$STACK/app/version"
publish "v7b chmod"
$API DeployStackIfChanged
[ "$(ids e2e-web)" != "$WEB_ID_BEFORE" ] || fail "web was not restarted after its motd became executable"
[ "$(ids e2e-app)" != "$APP_ID_BEFORE" ] || fail "app was not rebuilt after a context file became executable"
[ "$(ids e2e-worker)" = "$WORKER_ID_BEFORE" ] || fail "worker was recreated by a mode change it does not read"
hexec podman exec e2e-web test -x /motd.txt || fail "motd is not executable in web"
hexec podman exec e2e-app test -x /app/version || fail "version is not executable in the image"
$API DeployStackIfChanged | grep -q '"noop": true' || fail "Core and the agent disagree about executable bits"
# As after an upgrade: the saved state says nothing about modes.
STATE=$(hexec find / -xdev -path "*/state/$STACK.json" | head -1)
hexec cat "$STATE" | python3 -c 'import json, sys; s = json.load(sys.stdin); del s["executable"]; print(json.dumps(s))' > "$WORK/old-state.json"
docker exec -i "$HOST_NAME" tee "$STATE" < "$WORK/old-state.json" >/dev/null
WEB_ID_BEFORE=$(ids e2e-web); APP_ID_BEFORE=$(ids e2e-app)
$API DeployStack
[ "$(ids e2e-web) $(ids e2e-app)" = "$WEB_ID_BEFORE $APP_ID_BEFORE" ] || fail "a state file without modes restarted units"
echo "web and app restarted once, worker untouched"

log "9c. no_cache rebuilds a .build from scratch and restarts its container only if the image changed"
# A step that differs every build, so a rebuild without cache makes a new image.
sed -i.bak 's|^COPY . /app$|COPY . /app\nRUN date +%s%N > /built-at|' "$WORK/git/work/$STACK/app/Containerfile" && rm "$WORK/git/work/$STACK/app/Containerfile.bak"
grep -q '^RUN date' "$WORK/git/work/$STACK/app/Containerfile" || fail "could not add the RUN step"
publish "v8 built-at"
$API DeployStackIfChanged
BUILT_AT=$(hexec podman exec e2e-app cat /built-at)
IMG_BEFORE=$(hexec podman image inspect -f '{{.Id}}' localhost/e2e-app | sed 's/^sha256://')
APP_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-app)
WEB_ID_BEFORE=$(hexec podman inspect -f '{{.Id}}' e2e-web)
# journalctl --since takes whole seconds: wait out the second the last
# restart happened in, so it isn't counted.
sleep 1
SINCE=$(hexec date +%s)
NC_OUT=$($API no-cache) || { echo "$NC_OUT" | tail -30; fail "DeployStack no_cache failed"; }
echo "$NC_OUT"
echo "$NC_OUT" | head -1 | grep -q '"Rebuild Images", true\], \["Restart Units", true' || fail "no Rebuild Images stage before Restart Units"
echo "$NC_OUT" | grep -q '^app.build: .*podman.* build .*--no-cache' || fail "the build command does not show --no-cache"
echo "$NC_OUT" | grep -q "^localhost/e2e-app: ${IMG_BEFORE:0:12} -> " || fail "Rebuild Images does not show the old image ID"
echo "$NC_OUT" | grep -q '^image changed, restarting app.service$' || fail "app was not restarted for a changed image"
IMG_AFTER=$(hexec podman image inspect -f '{{.Id}}' localhost/e2e-app | sed 's/^sha256://')
[ "$IMG_AFTER" != "$IMG_BEFORE" ] || fail "the image ID did not change"
echo "$NC_OUT" | grep -q "${IMG_AFTER:0:12}" || fail "Rebuild Images does not show the new image ID"
[ "$(hexec podman exec e2e-app cat /built-at)" != "$BUILT_AT" ] || fail "the RUN step came from the cache"
[ "$(hexec podman inspect -f '{{.Id}}' e2e-app)" != "$APP_ID_BEFORE" ] || fail "app was not recreated"
[ "$(hexec podman inspect -f '{{.Image}}' e2e-app | sed 's/^sha256://')" = "$IMG_AFTER" ] || fail "app does not run the rebuilt image"
STARTS=$(hexec journalctl -u app.service --since "@$SINCE" --no-pager -o cat | grep -c '^Started app.service' || true)
[ "$STARTS" = 1 ] || fail "app.service started $STARTS times, expected once"
BUILDS=$(hexec journalctl -u app-build.service --since "@$SINCE" --no-pager -o cat | grep -c '^Starting app-build.service' || true)
[ "$BUILDS" = 1 ] || fail "app-build.service ran $BUILDS times, expected once"
[ "$(hexec podman inspect -f '{{.Id}}' e2e-web)" = "$WEB_ID_BEFORE" ] || fail "web was recreated by a rebuild of app"
[ -z "$(hexec find /etc/containers/systemd /run/containers/systemd -name '*.build.d' -o -name 'quomodo-no-cache.conf')" ] || fail "a no-cache drop-in was left behind"
hexec systemctl cat app-build.service | grep -q -- '--no-cache' && fail "app-build.service still builds without cache"
$API DeployStackIfChanged | grep -q '"noop": true' || fail "a no_cache deploy left Core and the agent disagreeing"
echo "rebuilt from scratch: ${IMG_BEFORE:0:12} -> ${IMG_AFTER:0:12}, app restarted once, drop-in gone"

# A reproducible build (fixed timestamps, nothing time-dependent) makes the
# same image without cache, so its container keeps running. Its context is
# the unit's directory and it copies all of it, so a drop-in placed there
# would change the image. Named by its container, as the UI's service
# Deploy does.
SAME="env E2E_STACK=e2e-same E2E_RUN_DIR=same $API"
mkdir -p "$WORK/git/work/same/ctx"
echo fixed > "$WORK/git/work/same/ctx/fixed.txt"
printf 'FROM docker.io/library/alpine:3.20\nCOPY . /src\nCMD ["sleep", "infinity"]\n' > "$WORK/git/work/same/ctx/Containerfile"
cat > "$WORK/git/work/same/same.build" <<UNIT
[Build]
ImageTag=localhost/e2e-same
SetWorkingDirectory=unit
File=ctx/Containerfile
PodmanArgs=--timestamp=0
UNIT
cat > "$WORK/git/work/same/same.container" <<UNIT
[Container]
Image=same.build
ContainerName=e2e-same
UNIT
publish "same"
$SAME create-stack >/dev/null
$SAME DeployStack >/dev/null
SAME_ID=$(hexec podman inspect -f '{{.Id}}' e2e-same)
SAME_IMG=$(hexec podman image inspect -f '{{.Id}}' localhost/e2e-same | sed 's/^sha256://')
SAME_OUT=$($SAME no-cache same.container) || { echo "$SAME_OUT" | tail -30; fail "DeployStack no_cache of same.container failed"; }
echo "$SAME_OUT"
echo "$SAME_OUT" | grep -q "^image unchanged (${SAME_IMG:0:12}), same.service not restarted$" || fail "a reproducible rebuild did not report the image unchanged"
[ "$(hexec podman image inspect -f '{{.Id}}' localhost/e2e-same | sed 's/^sha256://')" = "$SAME_IMG" ] || fail "the reproducible build made a new image"
[ "$(hexec podman inspect -f '{{.Id}}' e2e-same)" = "$SAME_ID" ] || fail "same was restarted for an unchanged image"
[ -z "$(hexec find /etc/containers/systemd /run/containers/systemd -name '*.build.d' -o -name 'quomodo-no-cache.conf')" ] || fail "a no-cache drop-in was left behind"
# A file the agent didn't write at the drop-in path: the rebuild refuses,
# leaves it, and restarts nothing.
# Its contents are exactly what the agent writes: that alone proves nothing.
hexec sh -c 'mkdir -p /etc/containers/systemd/same.build.d && printf "[Build]\nPodmanArgs=--no-cache\n[Service]\nRemainAfterExit=yes\n" > /etc/containers/systemd/same.build.d/quomodo-no-cache.conf'
SEEDED=$(hexec sha256sum /etc/containers/systemd/same.build.d/quomodo-no-cache.conf)
REFUSED=$($SAME no-cache same.container) && fail "a no_cache deploy overwrote a drop-in it didn't write"
echo "$REFUSED" | grep -q 'quomodo-no-cache.conf already exists' || { echo "$REFUSED" | tail -20; fail "the refusal does not name the existing drop-in"; }
[ "$(hexec sha256sum /etc/containers/systemd/same.build.d/quomodo-no-cache.conf)" = "$SEEDED" ] || fail "the existing drop-in was changed or removed"
[ "$(hexec podman inspect -f '{{.Id}}' e2e-same)" = "$SAME_ID" ] || fail "a refused rebuild restarted same"
echo "$REFUSED" | head -1 | grep -q "Write Stack Files" && fail "a refused rebuild wrote the stack files first"
hexec rm -r /etc/containers/systemd/same.build.d
$SAME DestroyStack >/dev/null
echo "unchanged image, container kept; a drop-in it didn't write refused"

log "9a. a container naming a .build's tag is not pulled, and the deploy warns"
# Image= the tag instead of Image=tagref.build: quadlet won't build it first,
# and podman can't pull a localhost/ tag. A one-shot, so the deploy doesn't
# start it against an image that may not exist yet.
TAGREF="env E2E_STACK=e2e-tagref E2E_RUN_DIR=tagref $API"
mkdir -p "$WORK/git/work/tagref/ctx"
printf 'FROM docker.io/library/alpine:3.20\nCMD ["true"]\n' > "$WORK/git/work/tagref/ctx/Containerfile"
cat > "$WORK/git/work/tagref/tagref.build" <<UNIT
[Build]
ImageTag=localhost/e2e-tagref:latest
SetWorkingDirectory=ctx
File=ctx/Containerfile
UNIT
cat > "$WORK/git/work/tagref/tagref.container" <<UNIT
[Container]
Image=localhost/e2e-tagref:latest
ContainerName=e2e-tagref
Exec=echo tagref ran
[Service]
Type=oneshot
UNIT
publish "tagref"
$TAGREF create-stack >/dev/null
TAGREF_OUT=$($TAGREF deploy-stage "Build Image References") || { echo "$TAGREF_OUT" | tail -20; fail "a stack whose container names a .build's tag did not deploy"; }
echo "$TAGREF_OUT" | head -1
echo "$TAGREF_OUT" | head -1 | grep -q '"Pull Image"' && { echo "$TAGREF_OUT"; fail "the deploy pulled an image the stack's .build makes"; }
echo "$TAGREF_OUT" | grep -q '"Build Image References", true' || { echo "$TAGREF_OUT"; fail "no Build Image References stage"; }
echo "$TAGREF_OUT" | grep -q "^WARNING: \(.*/\)\?tagref.container names the image tagref.build makes by its tag.*use Image=tagref.build" || { echo "$TAGREF_OUT"; fail "the warning does not name the container and Image=tagref.build"; }
hexec test -f /etc/containers/systemd/e2e-tagref/tagref.container || fail "tagref.container was not installed"
$TAGREF DestroyStack >/dev/null
echo "no pull, warned: $(echo "$TAGREF_OUT" | grep -o '^WARNING: .* by its tag')"

log "9b. a one-shot unit runs only when named, and pruning keeps the images of units with no container"
# A timer-started backup: Type=oneshot, inactive once it has run. Quadlet
# removes its container when it exits, as it does a stopped unit's.
cat > "$WORK/git/work/$STACK/nightly.container" <<UNIT
[Container]
Image=docker.io/library/busybox:1.36
ContainerName=e2e-nightly
Exec=echo backup done
[Service]
Type=oneshot
UNIT
# A long interval leaves the test in control of when the backup runs.
hexec sh -c 'cat > /usr/lib/systemd/system/nightly.timer <<"TIMER"
[Unit]
Description=Nightly backup test timer
[Timer]
OnActiveSec=1d
Unit=nightly.service
TIMER'
publish "v8 nightly"
$API DeployStackIfChanged || fail "a stack with a one-shot unit did not deploy"
hexec journalctl -u nightly.service --no-pager | grep -q "backup done" && fail "the deploy ran the one-shot; its timer should"
hexec systemctl start nightly.timer
$API job-health Idle Running active
$API deploy-services nightly.container || fail "a deploy naming the one-shot failed"
hexec journalctl -u nightly.service --no-pager | grep -q "backup done" || fail "a deploy naming the one-shot did not run it"
[ "$($API runs-and-exits)" = "nightly.container" ] || fail "Core does not mark nightly.container as a one-shot: $($API runs-and-exits)"
$API start-services nightly.container
[ "$(hexec journalctl -u nightly.service --no-pager | grep -c 'Finished nightly.service')" -ge 2 ] || fail "Run (StartStack on the unit) did not run the one-shot"
hexec podman container exists e2e-nightly && fail "the one-shot's container outlived it"
$API job-health Idle Running active
hexec systemctl stop nightly.timer
# Let systemd unload the stopped timer before the monitor checks it.
sleep 3
$API job-health Unhealthy Unhealthy inactive
hexec systemctl mask --now nightly.timer
sleep 3
$API job-health Unhealthy Unhealthy masked
hexec systemctl unmask nightly.timer
hexec systemctl start nightly.timer
$API job-health Idle Running active
# Force a service failure without leaving a container to reveal it.
hexec mkdir -p /etc/systemd/system/nightly.service.d
hexec sh -c 'printf "[Service]\nExecStart=\nExecStart=/usr/bin/false\n" > /etc/systemd/system/nightly.service.d/fail.conf'
hexec systemctl daemon-reload
hexec systemctl start nightly.service && fail "the failing job succeeded"
$API job-health Unhealthy Unhealthy active
hexec rm /etc/systemd/system/nightly.service.d/fail.conf
hexec systemctl daemon-reload
hexec systemctl start nightly.service
$API job-health Idle Running active
hexec systemctl stop nightly.timer
hexec rm /usr/lib/systemd/system/nightly.timer
hexec systemctl daemon-reload
hexec systemctl stop app.service
hexec podman container exists e2e-app && fail "e2e-app container still exists after stop"
# An image nothing uses, under two names.
hexec sh -c 'printf "FROM docker.io/library/alpine:3.20\nLABEL e2e=spare\n" | podman build -q -t localhost/e2e-spare:1 -f - /tmp >/dev/null'
hexec podman tag localhost/e2e-spare:1 localhost/e2e-spare:2
$API prune-images
hexec podman image exists docker.io/library/busybox:1.36 || fail "prune removed the one-shot's image"
hexec podman image exists localhost/e2e-app || fail "prune removed the image of the stopped app unit"
hexec podman image exists docker.io/library/alpine:3.20 || fail "prune removed an image running units use"
hexec podman image exists localhost/e2e-spare:1 && fail "prune kept an image nothing uses"
hexec podman image exists localhost/e2e-spare:2 && fail "prune kept the second name of an unused image"
echo "deployed the one-shot; kept busybox and localhost/e2e-app, removed e2e-spare under both names"

log "9d. a symlink inside the repo is followed, one out of it is skipped"
LINKS="env E2E_STACK=e2e-links E2E_RUN_DIR=links $API"
mkdir -p "$WORK/git/work/shared/conf" "$WORK/git/work/links"
cat > "$WORK/git/work/shared/linked.container" <<UNIT
[Container]
Image=docker.io/library/alpine:3.20
ContainerName=e2e-linked
Volume=./conf/main.cf:/main.cf:ro
Exec=sleep infinity
UNIT
echo "shared v1" > "$WORK/git/work/shared/conf/main.cf"
head -c 4096 /dev/urandom > "$WORK/git/work/shared/conf/blob.bin"
ln -s ../shared "$WORK/git/work/links/relay"
ln -s "$WORK/stack-outside" "$WORK/git/work/links/escape"
publish "links"
$LINKS create-stack >/dev/null
LINKS_OUT=$($LINKS deploy-stage "Skipped Symlinks") || { echo "$LINKS_OUT" | tail -20; fail "a stack with a linked folder did not deploy"; }
echo "$LINKS_OUT" | grep -q "^escape: " || { echo "$LINKS_OUT"; fail "the deploy does not name the link out of the repo"; }
echo "$LINKS_OUT" | grep -q "^relay: " && { echo "$LINKS_OUT"; fail "the link inside the repo was skipped"; }
LINKS_DIR=/etc/containers/systemd/e2e-links
hexec test ! -e $LINKS_DIR/escape || fail "the link out of the repo was installed"
hexec test ! -L $LINKS_DIR/relay || fail "relay was installed as a symlink, not a directory"
[ "$(hexec sha256sum $LINKS_DIR/relay/conf/blob.bin | cut -d' ' -f1)" = "$(sha256sum "$WORK/git/work/shared/conf/blob.bin" | cut -d' ' -f1)" ] || fail "the linked binary differs"
hexec podman exec e2e-linked cat /main.cf | grep -q "shared v1" || fail "the linked unit does not see its config"
echo "shared v2" > "$WORK/git/work/shared/conf/main.cf"
publish "shared v2"
$LINKS DeployStackIfChanged
hexec podman exec e2e-linked cat /main.cf | grep -q "shared v2" || fail "a change behind the link was not deployed"
$LINKS DestroyStack >/dev/null
hexec test ! -e $LINKS_DIR || fail "the linked stack's directory is still present"
echo "unit, text and binary deployed through the link; escape skipped"

log "10. destroy"
$API DestroyStack
hexec systemctl is-active web.service >/dev/null 2>&1 && fail "web.service still active after destroy"
hexec systemctl is-active e2e-pod.service >/dev/null 2>&1 && fail "e2e-pod.service still active after destroy"
hexec test ! -e /etc/containers/systemd/$STACK || fail "stack directory still present"
for i in $(seq 1 30); do
  [ "$($API state)" = "down" ] && break
  sleep 2
done
[ "$($API state)" = "down" ] || fail "destroyed stack is not Down"
echo "destroyed"

log "11. a rootless agent deploys alice's stack"
RL_SERVER=quomodo-e2e-alice; RL_STACK=e2e-rootless
RL="env E2E_SERVER=$RL_SERVER E2E_STACK=$RL_STACK E2E_RUN_DIR=rootless $API"
ALICE_UID=$(hexec id -u alice)
aexec() { hexec runuser -u alice -- env HOME=/home/alice XDG_RUNTIME_DIR=/run/user/$ALICE_UID "$@"; }
hexec loginctl enable-linger alice
for i in $(seq 1 30); do hexec systemctl is-active --quiet "user@$ALICE_UID.service" && break; sleep 1; done
hexec systemctl is-active --quiet "user@$ALICE_UID.service" || fail "lingering did not start alice's systemd"
aexec mkdir -p /home/alice/.config/quomodo /home/alice/.config/systemd/user
hexec install -o alice -g alice -m 644 /etc/quomodo/ca.pem /home/alice/.config/quomodo/ca.pem
hexec sh -c "cat > /home/alice/.config/quomodo/config.toml <<CFG
core_addresses = [\"wss://$BRIDGE_IP:$CORE_PORT\"]
core_tls_ca_file = \"/home/alice/.config/quomodo/ca.pem\"
connect_as = \"$RL_SERVER\"
logging.level = \"info\"
CFG
cat > /home/alice/.config/systemd/user/quomodo-agent.service <<'UNIT'
[Unit]
Description=Quomodo agent (rootless)
[Service]
ExecStart=/usr/local/bin/quomodo-agent --config-path %h/.config/quomodo/config.toml
Restart=always
RestartSec=2
[Install]
WantedBy=default.target
UNIT
chown -R alice:alice /home/alice/.config"
aexec systemctl --user daemon-reload
aexec systemctl --user enable --now quomodo-agent
RL_PUBKEY=$(aexec /usr/local/bin/quomodo-agent --config-path /home/alice/.config/quomodo/config.toml public-key)
[ -n "$RL_PUBKEY" ] || fail "no public key from the rootless agent"
$RL create-server "$RL_PUBKEY" | head -c 200; echo
for i in $(seq 1 30); do [ "$($RL server-state)" = "Ok" ] && break; sleep 1; done
[ "$($RL server-state)" = "Ok" ] || { aexec journalctl --user -u quomodo-agent --no-pager | tail -20; fail "rootless server never reached Ok"; }
aexec journalctl --user -u quomodo-agent --no-pager | grep -q "Running as alice ($ALICE_UID): rootless quadlets" || fail "the agent did not detect it runs rootless"
for i in $(seq 1 15); do [ "$($RL rootless-user)" = "alice" ] && break; sleep 1; done
[ "$($RL rootless-user)" = "alice" ] || fail "Core shows the agent as $($RL rootless-user), expected alice"
echo "rootless agent Ok, Core shows rootless (alice)"
ROOT_HOST=$($API host-name)
[ -n "$ROOT_HOST" ] && [ "$($RL host-name)" = "$ROOT_HOST" ] || fail "the agents report hosts '$ROOT_HOST' and '$($RL host-name)', expected one"
aexec systemctl --user stop quomodo-agent
for i in $(seq 1 90); do [ "$($RL server-state)" = "NotOk" ] && break; sleep 1; done
[ "$($RL server-state)" = "NotOk" ] || fail "rootless server still $($RL server-state) with its agent stopped"
[ "$($RL host-name)" = "$ROOT_HOST" ] && [ "$($RL rootless-user)" = "alice" ] \
  || fail "a disconnected agent shows host '$($RL host-name)' and user '$($RL rootless-user)', expected $ROOT_HOST and alice"
aexec systemctl --user start quomodo-agent
for i in $(seq 1 30); do [ "$($RL server-state)" = "Ok" ] && break; sleep 1; done
[ "$($RL server-state)" = "Ok" ] || fail "rootless server not Ok after its agent came back"
echo "both agents on host $ROOT_HOST; a disconnected agent keeps its host and user"

JOIN="env E2E_SERVER=$RL_SERVER E2E_STACK=e2e-rootless-joiner E2E_RUN_DIR=rootless-joiner $API"
$RL create-stack; echo
$JOIN create-stack >/dev/null
# The joiner deploys first and in parallel: r.network does not exist yet.
( $JOIN DeployStack > "$WORK/joiner-deploy.log" 2>&1; echo "exit=$?" >> "$WORK/joiner-deploy.log" ) &
JOIN_PID=$!
sleep 2
RL_DEPLOY=$($RL DeployStack) || { echo "$RL_DEPLOY"; fail "rootless DeployStack failed"; }
echo "$RL_DEPLOY" | grep -q '"User Targets", true' || { echo "$RL_DEPLOY"; fail "no User Targets stage in the rootless deploy"; }
aexec systemctl --user is-active r-pod.service r-member.service r-solo.service || { aexec journalctl --user -u r-pod.service -u r-member.service -u r-solo.service --no-pager | tail -30; fail "rootless units not active"; }
RD=/home/alice/.config/containers/systemd/$RL_STACK
[ "$(hexec stat -c %U "$RD/r.pod")" = "alice" ] || fail "rootless unit files are not alice's"
hexec test ! -e "/etc/containers/systemd/$RL_STACK" || fail "rootless stack written to the system quadlet dir"
# Slices count up from id 1 of alice's namespace, in file order: r-solo
# takes 1-65536, carved around uid 1000 = id 0 = alice; the pod 65537-131072.
hexec grep -q "^UIDMap=0:65537:65536$" "$RD/r.pod" || { hexec cat "$RD/r.pod"; fail "pod did not get rootless slice 1"; }
for want in "UIDMap=0:1:1000" "UIDMap=1000:0:1" "UIDMap=1001:1001:64535" "GIDMap=1000:0:1"; do
  hexec grep -q "^$want$" "$RD/r-solo.container" || { hexec cat "$RD/r-solo.container"; fail "r-solo is missing $want"; }
done
hexec grep -q '"e2e-rootless/r.pod": 1' /home/alice/.local/share/quomodo/idmap.json || { hexec cat /home/alice/.local/share/quomodo/idmap.json; fail "rootless slice table not recorded in alice's home"; }
# Rootless usage: cpu.stat is read whether or not the cpu controller is
# delegated to alice.
$RL usage || fail "no container usage for the rootless stack"
# On the host, slice 0 is alice's default range and slice 1 starts the one added after it.
host_map() { hexec cat "/proc/$(aexec podman inspect -f '{{.State.Pid}}' "$1")/uid_map" | awk 'NR==1 {print $1":"$2":"$3}'; }
[ "$(host_map r-solo)" = "0:524288:1000" ] || fail "r-solo runs on host ids $(host_map r-solo), expected 0:524288:1000"
[ "$(host_map r-member)" = "0:1000000:65536" ] || fail "pod member runs on host ids $(host_map r-member), expected 0:1000000:65536"
[ "$(aexec podman exec r-solo sh -c 'mkdir -p /tmp/o && chown 1000 /tmp/o && stat -c %u /tmp/o')" = "1000" ] || fail "uid 1000 in r-solo is not usable"
aexec journalctl --user -u r-solo.service --no-pager | grep -q "r-solo up" || fail "journalctl --user cannot read r-solo's log"
hexec podman ps --format '{{.Names}}' | grep -q r-solo && fail "alice's containers show up in root's podman"
echo "rootless: slices 1 and 65537 in alice's namespace, host 524288 and 1000000"
wait "$JOIN_PID" || true
grep -q '^exit=0$' "$WORK/joiner-deploy.log" || { cat "$WORK/joiner-deploy.log"; fail "the joiner stack failed when deployed in parallel with the stack owning its network"; }
aexec systemctl --user is-active --quiet joiner.service || { aexec journalctl --user -u joiner.service --no-pager | tail; fail "joiner.service not active"; }
echo "a stack joining another's network deployed in parallel, ahead of it"

hexec grep -q '^WantedBy=default.target$' "$RD/r-solo.container" || { hexec cat "$RD/r-solo.container"; fail "r-solo was installed without default.target"; }
docker restart -t 30 "$HOST_NAME" >/dev/null
# Watch from root only: runuser goes through PAM, which can open a session
# and start alice's systemd by itself, linger or not.
for i in $(seq 1 60); do [ "$(hexec pgrep -c -u alice conmon || true)" -ge 3 ] && break; sleep 2; done
[ "$(hexec pgrep -c -u alice conmon || true)" -ge 3 ] || { hexec journalctl -b --no-pager | tail -30; fail "alice's containers did not come back after a host restart"; }
# systemd 256 lists each user manager as a session of class "manager"; only a "user" one is a login.
hexec sh -c 'for s in $(loginctl list-sessions --no-legend | awk "{print \$1}"); do loginctl show-session "$s" -p Class --value; done' | grep -qx user && fail "a login session is open, so the restart proves nothing about linger"
aexec systemctl --user is-active r-pod.service r-member.service r-solo.service || fail "rootless units not active after the restart"
for i in $(seq 1 30); do [ "$($RL server-state)" = "Ok" ] && break; sleep 1; done
[ "$($RL server-state)" = "Ok" ] || fail "rootless agent did not reconnect after the restart"
echo "restart: rootless units back with no session, agent reconnected"

DUP="env E2E_SERVER=$RL_SERVER E2E_STACK=e2e-rootless-dup E2E_RUN_DIR=rootless $API"
$DUP create-stack >/dev/null
if DUP_OUT=$($DUP DeployStack 2>&1); then fail "a second stack with the same unit files deployed"; fi
echo "$DUP_OUT" | grep -q "r-solo.service is already r-solo.container's in stack directory 'e2e-rootless'" || { echo "$DUP_OUT" | tail -10; fail "the unit name refusal did not say why"; }
hexec test ! -e /home/alice/.config/containers/systemd/e2e-rootless-dup || fail "the refused stack still wrote files"
echo "same unit files in a second stack refused"

aexec systemctl --user kill -s KILL r-solo.service
for i in $(seq 1 20); do [ "$(aexec systemctl --user is-active r-solo.service)" = failed ] && break; sleep 1; done
[ "$(aexec systemctl --user is-active r-solo.service)" = failed ] || fail "r-solo did not fail after SIGKILL"
RL_FIX=$($RL DeployStack) || { echo "$RL_FIX"; fail "the redeploy after r-solo failed did not succeed"; }
echo "$RL_FIX" | grep -q '"Units Not Running", true' || { echo "$RL_FIX"; fail "the redeploy did not notice r-solo was down"; }
aexec systemctl --user is-active --quiet r-solo.service || fail "r-solo still down after a redeploy with no changes"
echo "a failed unit started again by a redeploy with no changes"

sed -i '/^\[Container\]/a PublishPort=80:8080' "$WORK/git/work/rootless/r-solo.container"
publish "rootless low port"
hexec sysctl -q -w net.ipv4.ip_unprivileged_port_start=1024
if PORT_OUT=$($RL DeployStackIfChanged 2>&1); then fail "deployed host port 80 rootless"; fi
echo "$PORT_OUT" | grep -q "cannot publish host ports below 1024" || { echo "$PORT_OUT" | tail -10; fail "the port refusal did not say why"; }
hexec grep -q PublishPort "$RD/r-solo.container" && fail "the refused deploy still wrote files"
echo "port 80 refused before anything was written"

$JOIN DestroyStack >/dev/null
$RL DestroyStack
aexec systemctl --user is-active r-solo.service >/dev/null 2>&1 && fail "r-solo.service still active after destroy"
hexec test ! -e "$RD" || fail "rootless stack directory still present"
hexec grep -q '"e2e-rootless/r.pod": 1' /home/alice/.local/share/quomodo/idmap.json || fail "destroy gave back a slice"
echo "rootless stack destroyed, slices kept"

log "12. signed deploys"
SG_STACK=e2e-signed; SG_DIR=/etc/containers/systemd/$SG_STACK
SG="env E2E_STACK=$SG_STACK E2E_RUN_DIR=signed $API"
mkdir -p "$WORK/git/work/signed"
signed_unit() {
  cat > "$WORK/git/work/signed/signed.container" <<UNIT
[Container]
Image=docker.io/library/alpine:3.20
ContainerName=e2e-signed
Exec=sh -c 'echo $1; exec sleep infinity'
[Install]
WantedBy=multi-user.target
UNIT
}
signed_unit v1
mkdir -p "$WORK/git/work/before"
sed 's/e2e-signed/e2e-before/' "$WORK/git/work/signed/signed.container" > "$WORK/git/work/before/before.container"
mkdir -p "$WORK/git/work/late"
sed 's/e2e-signed/e2e-late/; /^Image=/a Secret=[[E2E_MISSING]],type=env,target=X' "$WORK/git/work/signed/signed.container" > "$WORK/git/work/late/late.container"
publish "signed v1"; V1=$($GIT rev-parse HEAD)
BF="env E2E_STACK=e2e-before E2E_RUN_DIR=before $API"
$BF create-stack >/dev/null
$BF DeployStack
# What someone who signs has: a clone, and a key. Throwaway keys in files
# here. The agent's tests cover security keys.
git clone -q "$WORK/git/e2e.git" "$WORK/laptop"
for key in key spare other; do ssh-keygen -q -t ed25519 -N '' -f "$WORK/$key"; done
sign() {
  (cd "$WORK/laptop" && printf 'y\ny\n' | XDG_CONFIG_HOME="$WORK/config" GIT_CONFIG_GLOBAL=/dev/null \
    GIT_COMMITTER_NAME=e2e GIT_COMMITTER_EMAIL=e2e@test "$ROOT/scripts/quomodo-sign" --key "$WORK/${KEY:-key}" "$@") \
    && git -C "$WORK/git/e2e.git" update-server-info
}
expect() { # <text> <command...>: the command's output has the text
  local want=$1 out; shift
  out=$("$@" 2>&1) || true
  grep -qF -- "$want" <<< "$out" || { echo "$out" | tail -30; fail "expected '$want' from: $*"; }
}
set_signed() { # <server helper> <on|off>: wait for Core to see the agent's setting
  for i in $(seq 1 60); do [ "$($1 server-state)" = "Ok" ] && [ "$($1 signed-deploys)" = "$2" ] && return; sleep 1; done
  fail "Core shows signed_deploys as $($1 signed-deploys), expected $2"
}
awaits() { # <helper> <target>: Core shows how to sign the latest commit
  local shown want="$2 --commit $($GIT rev-parse HEAD)"
  shown=$($1 awaiting)
  [ "$shown" = "$want" ] || { echo "Core shows '$shown', expected '$want'"; return 1; }
}
hexec sh -c "cat > /etc/quomodo/signed-deploys.toml <<CFG
host = \"web-01\"
signers = [
  \"$(cat "$WORK/key.pub")\",
  \"$(cat "$WORK/spare.pub")\",
]
[[stack]]
name = \"$SG_STACK\"
repo = \"http://$BRIDGE_IP:$GIT_PORT/e2e.git\"
run_directory = \"signed\"
[[stack]]
name = \"e2e-before\"
repo = \"http://$BRIDGE_IP:$GIT_PORT/e2e.git\"
run_directory = \"before\"
[[stack]]
name = \"e2e-late\"
repo = \"http://$BRIDGE_IP:$GIT_PORT/e2e.git\"
run_directory = \"late\"
CFG
chmod 644 /etc/quomodo/signed-deploys.toml
echo 'signed_deploys = \"/etc/quomodo/signed-deploys.toml\"' >> /etc/quomodo/config.toml"
hexec systemctl restart quomodo-agent
set_signed "$API" True
$SG create-stack >/dev/null
$SG update-stack '{"webhook_secret": "e2e-hook-secret"}'
awaits "$SG" "web-01/$SG_STACK=signed" || fail "an unsigned stack does not show as awaiting a signature"
for typ in DeployStack DeployStackIfChanged; do
  OUT=$($SG try $typ "{\"stack\": \"$SG_STACK\"}")
  grep -q "success: True" <<< "$OUT" && grep -q "quomodo-sign web-01/$SG_STACK=signed" <<< "$OUT" || { echo "$OUT"; fail "$typ of an unsigned stack did not wait for a signature"; }
done
hexec test ! -e $SG_DIR || fail "an unsigned stack was installed"
echo "unsigned: waiting, not failed, nothing installed"
awaits "$BF" "web-01/e2e-before=before" || fail "a stack deployed before signing was on does not show as awaiting a signature"
expect "Waiting for a signature" $BF try DeployStackIfChanged '{"stack": "e2e-before"}'
hexec podman container exists e2e-before || fail "turning signing on stopped a running stack"
echo "deployed before signing was on: keeps running, and shows it awaits a signature"

# Nothing is signed for it, so its missing secret matters to nobody. Core
# knows that without the agent.
LT="env E2E_STACK=e2e-late E2E_RUN_DIR=late $API"
hexec systemctl stop quomodo-agent
for i in $(seq 1 60); do [ "$($API server-state)" != Ok ] && break; sleep 1; done
[ "$($API server-state)" != Ok ] || fail "the server still shows Ok without its agent"
OUT=$($LT create-stack); grep -q '"name": "e2e-late"' <<< "$OUT" || { echo "$OUT"; fail "a stack created while the agent was away was checked as if it took unsigned files"; }
hexec systemctl start quomodo-agent
set_signed "$API" True
awaits "$LT" "web-01/e2e-late=late" || fail "a stack created while the agent was away does not show as awaiting a signature"
echo "created while the agent was away: Core still knows it only takes signed deploys"

running() { hexec podman logs --tail 1 e2e-signed 2>/dev/null || true; }
runs() { # <version> <when>
  # The deploy that started it still has things to store.
  for i in $(seq 1 60); do [ "$(running)" = "$1" ] && { $SG idle; return; }; sleep 1; done
  tail -20 "$WORK/core.log"; fail "'$(running)' runs $2, expected $1"
}
newest_tag() { git -C "$WORK/git/e2e.git" for-each-ref --format='%(refname)' refs/tags/quomodo | tail -1; }
sign "web-01/$SG_STACK=signed" >/dev/null || fail "quomodo-sign failed"
$SG push-hook "$(newest_tag)"
runs v1 "after signing it"
for i in $(seq 1 30); do [ "$($SG state)" = running ] && break; sleep 2; done
[ "$($SG awaiting)" = no ] || fail "still awaiting a signature after a signed deploy"
$SG DeployStackIfChanged | grep -q '"noop": true' || fail "a second DeployStackIfChanged redeployed the signed commit"
echo "signed: the push webhook deployed v1"

# The signature covers executable bits, so changing one waits for the next.
chmod +x "$WORK/git/work/signed/signed.container"; publish "signed v1, executable"
awaits "$SG" "web-01/$SG_STACK=signed" || fail "a changed executable bit does not show as awaiting a signature"
expect "Waiting for a signature" $SG try DeployStackIfChanged "{\"stack\": \"$SG_STACK\"}"
hexec test ! -x $SG_DIR/signed.container || fail "an executable bit nobody signed was installed"
sign "web-01/$SG_STACK" >/dev/null || fail "quomodo-sign failed for an executable bit"
$SG DeployStackIfChanged | grep -q '"noop": false' || fail "a signed executable bit did not deploy"
hexec test -x $SG_DIR/signed.container || fail "a signed executable bit was not installed"
$SG DeployStackIfChanged | grep -q '"noop": true' || fail "a signed executable bit deployed twice"
[ "$($SG awaiting)" = no ] || fail "still awaiting a signature for an executable bit that is signed"
echo "an executable bit alone: waits, and deploys once it is signed"

# What ran before signing was on is deployed once it is signed, which
# restarts nothing. What is merged after that waits.
started() { hexec podman inspect -f '{{.State.StartedAt}}' e2e-before; }
SINCE=$(started)
sign "web-01/e2e-before=before" >/dev/null || fail "quomodo-sign failed for a stack that ran already"
$BF DeployStackIfChanged | grep -q '"noop": false' || fail "the first signature of what runs did not deploy"
$BF DeployStackIfChanged | grep -q '"noop": true' || fail "the first signature of what runs deployed twice"
[ "$(started)" = "$SINCE" ] || fail "signing what runs restarted it"
echo "# merged" >> "$WORK/git/work/before/before.container"; publish "change before"
awaits "$BF" "web-01/e2e-before=before" || fail "a change after the first signature does not show as awaiting one"
echo "signed what ran already: deployed without a restart, and the next change waits"

# Its secret can't be resolved, which matters to nobody before it is signed.
signed_unit v2; sed -i '/^Image=/a Secret=[[E2E_MISSING]],type=env,target=X' "$WORK/git/work/signed/signed.container"
publish "signed v2 with a missing secret"; MISSING=$($GIT rev-parse HEAD)
expect "Waiting for a signature" $SG try DeployStackIfChanged "{\"stack\": \"$SG_STACK\"}"
$SG update-stack '{"webhook_secret": "e2e-hook-secret", "links": ["https://example.com"]}'
signed_unit v2; publish "signed v2"
$SG push-hook refs/heads/main
expect "Waiting for a signature" $SG try DeployStackIfChanged "{\"stack\": \"$SG_STACK\"}"
awaits "$SG" "web-01/$SG_STACK=signed" || fail "a merged change does not show as awaiting a signature"
expect "which is not the latest" $SG try DeployStack "{\"stack\": \"$SG_STACK\"}"
$SG RestartStack >/dev/null || fail "RestartStack failed on a signed host"
runs v1 "with only v1 signed"
echo "merged, not signed: v1 keeps running and restarts"

KEY=other sign "web-01/$SG_STACK=signed" >/dev/null || fail "quomodo-sign failed with the other key"
expect "not in this host's signers" $SG try DeployStack "{\"stack\": \"$SG_STACK\"}"
expect "not in this host's signers" $SG try DeployStackIfChanged "{\"stack\": \"$SG_STACK\"}"
expect "Refused the tag" $SG sync-signed
$SG create-procedure
$SG push-hook "$(newest_tag)" procedure main
sleep 5
[ "$($SG procedure-runs)" = 0 ] || fail "a tag ran a Procedure whose webhook is for main"
drop_newest_tag() {
  git -C "$WORK/git/e2e.git" update-ref -d "$(newest_tag)"
  git -C "$WORK/git/e2e.git" update-server-info
}
drop_newest_tag
$SG update-stack '{"pre_deploy": {"path": "", "command": "touch /tmp/from-core"}}'
expect "Core sent a pre deploy command" $SG try DeployStack "{\"stack\": \"$SG_STACK\"}"
hexec test ! -e /tmp/from-core || fail "Core's pre deploy command ran"
$SG update-stack '{"pre_deploy": {"path": "", "command": ""}, "run_directory": "e2e"}'
expect "run directory" $SG try DeployStack "{\"stack\": \"$SG_STACK\"}"
$SG update-stack '{"run_directory": "signed"}'
$SG create-repo
for req in "DestroyStack {\"stack\":\"$SG_STACK\"}" "PruneSystem {\"server\":\"$HOST_NAME\"}" "CloneRepo {\"repo\":\"e2e-repo\"}"; do
  expect "only takes signed deploys" $SG try ${req%% *} "${req#* }"
done
runs v1 "after the refusals"
echo "refused: another key, a pre deploy command, another run directory, destroy, prune, clone"

KEY=spare; mkdir -p "$WORK/config/quomodo"; cat "$WORK/key.pub" "$WORK/spare.pub" > "$WORK/config/quomodo/signers"
sign > "$WORK/sign.log" || { cat "$WORK/sign.log"; fail "quomodo-sign with the spare key failed"; }
unset KEY
grep -q -- "-Exec=sh -c 'echo v1" "$WORK/sign.log" && grep -q "+Exec=sh -c 'echo v2" "$WORK/sign.log" || { cat "$WORK/sign.log"; fail "quomodo-sign did not show the diff since v1"; }
# Not by any tag that names the Stack: only the one the agent goes by.
$SG push-hook "refs/tags/quomodo/web-02/$SG_STACK/20990101T000000Z"
sleep 5
[ "$(running)" = v1 ] || fail "another host's tag deployed what was signed for this one"
$SG push-hook "$(newest_tag)" procedure __ANY__
runs v2 "after signing it"
[ "$($SG procedure-runs)" = 1 ] || fail "the signature ran the Procedure $($SG procedure-runs) times"
drop_newest_tag
expect "already deployed" $SG try DeployStack "{\"stack\": \"$SG_STACK\"}"
runs v2 "after an older tag was offered"
hexec sh -c 'ls -A /var/lib/quomodo/signed/work' | grep -q . && fail "a signed checkout was left behind"
echo "v2 signed with the spare key deployed by a Procedure's webhook, v1's older tag refused"

# Back to v1, while v2 is what runs and what the branch holds.
sign --commit "$V1" "web-01/$SG_STACK" >/dev/null || fail "quomodo-sign failed for an older commit"
$SG push-hook "$(newest_tag)"
runs v1 "after signing the older commit again"
awaits "$SG" "web-01/$SG_STACK=signed" || fail "v2 does not show as awaiting a signature after going back"
echo "going back: v1 signed again, and the push webhook deployed it"

# A secret nobody can resolve does matter once its commit is signed.
sign --commit "$MISSING" "web-01/$SG_STACK" >/dev/null || fail "quomodo-sign failed for the commit with the missing secret"
expect "'secrets_collection' is not set" $SG update-stack '{"links": ["https://example.com/2"]}'
sign --commit "$V1" "web-01/$SG_STACK" >/dev/null || fail "quomodo-sign failed for v1 once more"
runs v1 "after a signed commit with a missing secret"

# A signed commit Core never saw as the latest, with more than mongo holds:
# Core stores an image name in the file and in the unit it reads from it.
for i in 1 2 3 4 5; do
  python3 -c "print('[Container]\nImage=' + 'x' * 900000)" > "$WORK/git/work/signed/big$i.container"
done
publish "signed with huge units"; BIG=$($GIT rev-parse HEAD)
rm "$WORK"/git/work/signed/big?.container; publish "signed without them"
sign --commit "$BIG" "web-01/$SG_STACK" >/dev/null || fail "quomodo-sign failed for the commit with huge units"
expect "too large to store" $SG try DeployStack "{\"stack\": \"$SG_STACK\"}"
hexec test ! -e $SG_DIR/big1.container || fail "files Core can't store were installed"
sign --commit "$V1" "web-01/$SG_STACK" >/dev/null || fail "quomodo-sign failed for v1 after the huge units"
runs v1 "after a signed commit that is too large to store"
echo "refused: a signed commit too large to store, before it changes the host"

# The same by a ResourceSync, which compares files by itself. No webhook or
# refresh tells Core of the signature first.
expect "nothing to deploy" $SG sync-signed
sign "web-01/$SG_STACK" >/dev/null || fail "quomodo-sign failed for v2 again"
$SG push-hook "$(newest_tag)"
runs v2 "after signing v2 again"
sign --commit "$V1" "web-01/$SG_STACK" >/dev/null || fail "quomodo-sign failed for v1 again"
# With a change that is no reason to deploy by itself.
$SG create-git-account
expect "is not deployed" $SG sync-signed '{"git_account": "e2e-account"}'
runs v1 "after a sync with v1 signed again"
expect "nothing to deploy" $SG sync-signed
echo "going back: a ResourceSync deployed v1 too, once"

# The policy and the sync's file move a Stack at once. Where it was is no
# longer in the policy, and that is no failure.
mv "$WORK/git/work/late" "$WORK/git/work/moved"; publish "move late"
hexec sed -i 's/^run_directory = "late"/run_directory = "moved"/' /etc/quomodo/signed-deploys.toml
OUT=$($LT sync-signed '{"run_directory": "moved"}' 2>&1) || { echo "$OUT"; fail "a sync that moved a stack along with the policy failed"; }
awaits "$LT" "web-01/e2e-late=moved" || fail "a stack a sync moved does not show as awaiting a signature"
echo "moved by a ResourceSync and the policy at once"

# A Stack the sync creates counts as well.
OUT=$(env E2E_STACK=e2e-unlisted E2E_COPY=$SG_STACK $API sync-signed 2>&1) || true
grep -q "RunSync failed.*e2e-unlisted.*signed deploys policy" <<< "$OUT" || { echo "$OUT"; fail "a sync that created a stack the host refuses did not fail"; }
echo "refused: a ResourceSync that creates a stack the policy doesn't have fails"

# The rootless agent, with a policy alice could change, then root's.
hexec sh -c "install -o alice -m 644 /etc/quomodo/signed-deploys.toml /home/alice/policy.toml
echo 'signed_deploys = \"/home/alice/policy.toml\"' >> /home/alice/.config/quomodo/config.toml"
aexec systemctl --user restart quomodo-agent
set_signed "$RL" True
RS="env E2E_SERVER=$RL_SERVER E2E_STACK=e2e-rootless-signed E2E_RUN_DIR=signed $API"
$RS create-stack >/dev/null
expect "must be owned by uid 0" $RS try DeployStack '{"stack": "e2e-rootless-signed"}'
hexec sed -i 's#/home/alice/policy.toml#/etc/quomodo/signed-deploys.toml#' /home/alice/.config/quomodo/config.toml
aexec systemctl --user restart quomodo-agent; sleep 2
set_signed "$RL" True
expect "Stack 'e2e-rootless-signed' is not in this host's signed deploys policy" $RS try DeployStack '{"stack": "e2e-rootless-signed"}'
echo "rootless: a policy alice owns is refused, root's is read"

# Turned off and on again, with a podman too slow for Core's next poll to end.
# What Core does meanwhile goes by what the agent says now, not by that poll.
hexec sed -i '/^signed_deploys/d' /etc/quomodo/config.toml
hexec systemctl restart quomodo-agent
set_signed "$API" False
$SG DeployStack; $BF DeployStack
runs v2 "with signed deploys off"
sign --commit "$V1" "web-01/$SG_STACK" >/dev/null || fail "quomodo-sign failed for v1 while signing was off"
hexec sh -c 'printf "%s\n" "#!/bin/sh" "[ \"\$1\" != ps ] || sleep 12" "exec /usr/bin/podman \"\$@\"" > /usr/local/bin/podman
chmod 755 /usr/local/bin/podman
echo "signed_deploys = \"/etc/quomodo/signed-deploys.toml\"" >> /etc/quomodo/config.toml'
RESTART_AT=$(hexec date +%s)
hexec systemctl restart quomodo-agent
for i in $(seq 1 60); do relogged && break; sleep 0.5; done
relogged || fail "the agent did not reconnect with signed deploys on again"
[ "$($API signed-deploys)" = False ] || fail "Core polled the agent before this could test anything"
$SG push-hook "$(newest_tag)"
expect "is not deployed" $BF sync-signed
runs v1 "after a signature pushed right after signing was turned on"
hexec rm /usr/local/bin/podman
set_signed "$API" True
echo "turned on again: a pushed signature and a ResourceSync count at once"

signed_unit v3; sed -i '/^Secret=/d' "$WORK/git/work/moved/late.container"
publish "signed v3"
awaits "$LT" "web-01/e2e-late=moved" || fail "a stack that was never signed does not show as awaiting a signature"
hexec sed -i '/^signed_deploys/d' /etc/quomodo/config.toml
hexec systemctl restart quomodo-agent
set_signed "$API" False
# Core last stored that it waits for a signature.
expect "e2e-late" $LT sync-signed
hexec podman container exists e2e-late || fail "a sync did not deploy a stack that no longer needs a signature"
$SG DeployStackIfChanged
runs v3 "with signed deploys off"
[ "$($SG awaiting)" = no ] || fail "awaiting a signature with signed deploys off"
# As before signing was ever on: a missing secret is an answer to the
# request, not a deploy that fails, whether the stack runs or not.
signed_unit v4; sed -i '/^Image=/a Secret=[[E2E_MISSING]],type=env,target=X' "$WORK/git/work/signed/signed.container"
publish "v4 with a missing secret"
$SG StopStack >/dev/null
for i in $(seq 1 30); do [ "$($SG state)" != running ] && break; sleep 1; done
OUT=$($SG try DeployStackIfChanged "{\"stack\": \"$SG_STACK\"}")
grep -q "secrets_collection\|E2E_MISSING" <<< "$OUT" && ! grep -q '^\[' <<< "$OUT" || { echo "$OUT"; fail "a stopped stack with a missing secret was queued to deploy"; }
$SG DestroyStack
echo "off again: v3 deployed unsigned, and Core can destroy the stack"

log "PASS"
