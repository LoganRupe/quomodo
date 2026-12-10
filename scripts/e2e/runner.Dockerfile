# Where e2e.sh runs itself on macOS. Docker there runs in a Linux VM
# (Docker Desktop, Rancher Desktop, colima), so Core and the agent must be
# Linux binaries and Core must bind the VM's docker bridge address. This
# container runs on the VM's host network and drives the VM's docker.
FROM rust:1.98.0-bookworm
COPY --from=docker:27.5.1-cli /usr/local/bin/docker /usr/local/bin/docker
RUN apt-get update && apt-get install -y --no-install-recommends python3 openssl git curl && rm -rf /var/lib/apt/lists/*
RUN git config --global --add safe.directory '*'
