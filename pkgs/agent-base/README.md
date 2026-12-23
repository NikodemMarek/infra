# agent-base

Container sandbox for agent sessions.

| Package | File | What it is |
|---------|------|------------|
| `agent-base-image` | `image.nix` | thin image: nix, `claude`, jj, git, `gh`, `agent-relay`; no toolchains, `/nix/store` and the nix-daemon socket come from the host; `jw`, `dashboard` and `event-pub` are shims that forward to the host through `agent-relay` |
| `agent-egress-hook` | `egress.nix` | OCI hook dir (`hooks.d`) that blocks private and link-local ranges in a container's network namespace, DNS to `169.254.1.1` excepted; `passthru.ranges` lists them |
| `agent-sandbox` | `sandbox.nix` | launcher jw puts in front of a worker's or (`jw agent --sandbox`, `--coordinator`) a coordinator's `claude` when built with `jw.override {sandbox = ...;}` (`yenn`): runs it in the image through rootless podman |

## agent-sandbox container

| | |
|--|--|
| Mounts | the session's clone, `/nix/store` and the nix-daemon socket (read-only), the knowledge file and the `topics/` directory next to it (read-only), the session's claude config dir, its run dir (`XDG_RUNTIME_DIR`), the `agent-relay` socket of a per-session relay |
| Env | the login token; a coordinator also the `coordinatorSecrets` (e.g. `GH_TOKEN`) |
| `--desktop` | the user's Wayland socket and `agent-desktop`; not with `--coordinator` |
| Memory | 6 GB |
| Network | outbound through pasta, `agent-egress-hook` rejects private, tailnet, cluster and link-local ranges (only the internet is reachable); DNS only through pasta's forwarder |

`agent-sandbox --offline [--write DIR]... [--read DIR]... -- CMD...` runs CMD in a throwaway container with no network, relay or secrets (the head read and `git upload-pack` for take).
