# infra

README.md is the reference (sections Layout, Hosts, Dev shell, Installing a new host, Updating hosts, Secrets, Persistence, Packages, External infrastructure, Cluster, Backups; Kubernetes secrets and Nix cache are under Cluster): read the section you need instead of guessing. Each tool documents itself in `pkgs/<name>/README.md`; the root README keeps one linked line per tool. This file holds the rules for working in the repo.

## Repo

- Keep the repo generic. Workflow-specific config belongs in dotfiles.
- `claude` stays free of jw: what jw sessions need goes into `pkgs/jw/claude`. jw starts `claude-worker` (`pkgs/claude-worker`) from `PATH` for every session; it depends on `claude` only, never on jw.
- No comments in code or manifests (CLI help text and required tool annotations aside): names, types and structure explain the code, the why goes in the commit message.
- No test suites for small glue scripts (wrappers, handlers, loops). Libraries and CLIs (Rust, Python) get tests.
- One-time data migrations are done by hand (`kubectl exec`/`cp`), not with initContainers, hooks or jobs in the repo.
- Config files mounted into pods go through `configMapGenerator` in the directory's `kustomization.yaml` (as in `mail-hook`), so a change rolls the pod.
- The cluster is `clusters/dijkstra` and Flux applies `main`. Never edit `gotk-*.yaml`.
- The default checkout can lag `trunk()`: read code from a `trunk()` workspace or `jj file show -r 'trunk()' <path>`.
- Keep the README per-host hardware sections (`geralt`, `yenn`, `regis`: parts, slots, BIOS) complete when trimming the README. Match NICs by driver, USB ids or path; a MAC may be hardcoded where it is needed (e.g. Wake-on-LAN), don't move it into a secret.
- Never run or plan `--privileged` containers or pods, not even to verify something (one damaged a host). Use a device plugin (Intel GPU) or explicit devices plus cgroup rules.
- Industry standard over clever repo-local: tofu state lives in a remote backend (S3-compatible object storage), not encrypted in git; GitHub is out of tofu scope. Small cluster glue is a stock upstream image plus a ConfigMap (Redpanda Connect, as in `mail-hook`), not an own nix image that needs a deploy and tag pinning per change.
- No tailnet IP literals in Nix or CI: Nix reads `tailnet.ips` (`host/features/global/networking.nix`), workflows `tailscale ip -4 <host>`, a rebuilt tailnet then needs one edit. Keep an IP only where a name can't work (k3s node IP, NFS export ACL, `nix-cache` behind Garage's `Host`-based bucket routing).
- Tests use `example.com`, never the real domain; manifests take the real domain from one source (`${DOMAIN}`), except the dns Corefile (escaped regexes, `substitute: disabled`).
- The sessions root differs per host: take it as an option (jw `sessionsRoot`, claude `trustedDir`), never hardcode a sessions root (`$HOME/sessions` is only the default).
- Every session starts through `jw agent` (agents and the task event handler included) or `mate` (the one supervisor session, `pkgs/claude-mate`); `jw agent` always makes the session its own jj clone at `<sessionsRoot>/<name>` (start point revision or bookmark, default `trunk()`; the repo is a registered name or a clone URL); no raw shpool/claude launchers, so every session has a jw record. Session status for notifications and supervision has one source of truth: the jw session record written by the agent hooks (reap's idle-kill guard alone reads Claude's registry).
- Stack queries are `jj stack <verb>` (e.g. `jj stack status`), not new `jj upload` verbs; bare `jj stack` is the log alias (`pkgs/jujutsu/config.toml`).
- The NATS event bus is the hub for agent/session communication (task dispatch, messages, notifications): producers (quick-capture) only publish an event, a handler in `pkgs/event-handlers/handlers` does the work.
- The agent user units are defined once in `modules/agents/units.nix` (home-manager section form) and rendered by `modules/host/agents.nix` (NixOS units on `yenn`, which must never get home-manager) and `modules/home/agents.nix` (the work laptop, consumed from dotfiles as `homeModules.agents`). Change a unit there, not per host; per-machine differences are `services.agents` options.
- The address of the dashboard server is `pkgs.dashboard.serverUrl`, overridden by an overlay in the host config: not an environment variable, because running sessions keep the old one, and not set in a module, because `runNixOSTest` has read-only overlays.
- Quick-capture popups are a minimal launcher extension (rofi/fuzzel), not a TUI.
- The user talks to agents through the first mate: no per-session status bars, inboxes or "unseen" marks (agent-inbox was dropped for that). Phone access is our own UI, not Matrix (needs the cluster link, unreliable).
- jw grew into agent interaction by accident: new agent-facing features (usage, notifications, phone UI) go in their own package or an event handler, not new jw subcommands.
- Agent sessions build only through the nix-daemon of the host they run on, as untrusted clients: the agent image (`agent-base`) carries no toolchains and no dev shell, checks are flake checks, there are no Nix builder pods, only root daemons hold builder keys and only CI signs `nix-cache`.

## Check

Pick the narrowest check that proves the change:

- One package: `nix build .#<pkg>`. Python packages run their tests during the build; Rust crates don't (`doCheck = false`, so host builds and deploys stay fast): `nix build -L --no-link .#checks.x86_64-linux.tests.<crate>`, or `.tests` for all. CI (`tests.yml`) runs all on PRs that touch its `paths`.
- A host: `nix build --dry-run .#nixosConfigurations.<host>.config.system.build.toplevel --override-input secrets path:<dir>`, where `<dir>` holds an (empty) `<host>.yaml`. `secrets-stub` has no files, so evaluation fails without the override. A full (non-dry) build or deploy needs `key: x` in `<host>.yaml` for every sops secret the host uses, else the manifest build fails; the empty file is enough for the dry run. CI (`hosts.yml`) builds every host on PRs that touch a path in its `paths` list. When a host starts reading a new top-level path, add it there, else a PR touching only that path is not built.
- The `matrix-gateway` image: `nix build .#packages.aarch64-linux.matrix-gateway-image` (aarch64 builds on `yenn` through binfmt). CI (`images.yml`) builds it on PRs.
- The `dashboard` image: `nix build .#packages.aarch64-linux.dashboard-image` (a stream script: run it to get the tarball). CI (`images.yml`) builds it on PRs.
- The cluster: `flux build kustomization flux-system --path ./clusters/dijkstra --kustomization-file ./clusters/dijkstra/flux-system/gotk-sync.yaml --dry-run`. `kustomize build clusters/dijkstra` fails: there is no `kustomization.yaml` there, Flux generates one. Against the live API: `kubectl apply --dry-run=server -f <file>`.
- OpenTofu: `tofu fmt`, `tofu validate` and `tofu init -backend=false` run without a token.

Rules:

- Where no secrets dir can be created, dry-run `.config.system.path` and `.config.system.build.etc` of a host: they evaluate packages and units without the sops assertions.
- `nix eval` is blocked in agent sessions. Use the dry-run build, or `nix repl` with `:lf .` for single values (e.g. `nixosConfigurations.triss.config.services.k3s.role`).
- Build in a session clone (non-colocated: no `.git`, so nix sees the files as they are). In the colocated main checkout new files are invisible to `nix build .#` until `git add`ed. Never use `path:.#` there: it copies the git-ignored plaintext keys (`host/alp/key`, `host/*/ssh_host_ed25519_key`, `host/*/disk.key`) into the store.
- `nix flake check` doesn't work here: it evaluates every host against `secrets-stub`; build single checks instead.
- Lint: `nix build -L --no-link .#checks.x86_64-linux.pre-commit .#checks.x86_64-linux.clippy` runs every hook (treefmt, statix, deadnix, ruff, shellcheck) and clippy per Rust crate (from its package derivation) in the sandbox; CI (`lint.yml`) runs the same and fails on any finding. Hooks live only in the flake checks, the formatter config only in `treefmt.nix`. Fix findings in the files; disabling a rule (e.g. a `statix.toml`) needs the user's OK.
- Format with `nix fmt`. Check scripts with `bash -n` and `nix run nixpkgs#shellcheck -- -s bash`.
- Cluster: the dev shell sets `KUBECONFIG` to `~/.secrets/kubeconfig-dijkstra.yaml`. `~/.secrets` (mode 0700, files 0600, persisted under `/persist/data` on `yenn`) is the one place for hand-placed secrets with no better home (kubeconfigs, VPN configs); other projects' settings never point there, the user exports their paths by hand. `kubectl` is read-only unless asked. The cluster API is deliberately not reachable from devices off the home network: don't add or propose a tunnel for them.
- Hosts: `ssh maintenance@<host>`. Its sudo needs a password and a terminal (only deploy-rs activation is passwordless), so sudo steps go to the user.

## Secrets

- Never read, print or log secret values. They live in Bitwarden Secrets Manager (projects `hosts`, `tofu`, `cluster`), which only the user unlocks (`BWS_ACCESS_TOKEN`). Name the item and the command; the user runs it.
- Host sops files are built by `secrets-build` at deploy time, never committed.
- Host secret (README "Adding a secret"): declare `secrets.<name>` and read only `.path`; add the uppercased key to the host's profile in `secretspec.toml`; the user creates the item `<profile>/<KEY>` in the project `hosts`. Evaluation fails when usage and inventory diverge, so the host dry-run build is the check.
- Cluster secret (README "Kubernetes secrets"): add the key to the namespace's `external-secret.yaml` (ExternalSecret `secrets`); the user creates the item `<ns>/<key>` (lowercase) in the project `cluster`. Manifests read Secret `secrets`, key `<key>`.
- When the user generates a secret, remind them to save it in Bitwarden too.
- Velero backups exclude Secrets: after a restore they come back from Bitwarden through External Secrets.

## Deploy

Agents prepare changes and stacked PRs. Deploying and merging is the user's call unless asked. In a plan, list the user's steps in order.

- Merging to `main` deploys `geralt`, `regis` and `triss` (CI); changes under `tofu/` are applied by CI, the cluster by Flux.
- Hosts: `host-switch` (the current host, `yenn`) or `host-deploy <node>...` (deploy-rs as `maintenance`), only from a checkout at `trunk()`: an older one silently reverts what CI deployed to `geralt`, `regis`, `triss`. A NixOS switch restarts changed active user units, starts new wanted ones and stops removed ones, except the kept ones (`X-SwitchMethod = "keep-old"` in `modules/agents/units.nix`, `host/yenn/kept-user-units.nix`, or `restartIfChanged = false`). Kept units, and units whose secret alone changed, still need `systemctl --user restart <unit>`.
- Only `roach` and `yenn` are deployed by hand (`host-deploy`/`host-switch`, or `yenn` through `gh workflow run deploy -f host=yenn`) by design, not on merge. Everything else is never deployed by hand, neither by sessions nor by the user: every other host, cluster and tofu change goes through the pipeline. When asked to deploy, merge the PR after the checks and have a verifier worker wait for the deploy run with `forge run wait --commit <sha>` (the `sha` printed by `forge pr wait --for merge`).
- Cluster: Flux applies merged changes (`flux reconcile kustomization flux-system -n flux-system --with-source` to hurry). The Kustomization has no health checks, so check the pods yourself.
- Own images (`dashboard`, `matrix-gateway`): `images.yml` pushes `ghcr.io/nikodemmarek/<name>:main` on merge; the deployment pins `main@digest`, and Renovate bumps it on any day and merges that PR itself, some hours later (in a hurry, bump the digest by hand after the run). A new own image needs its name in the automerge rule in `.github/renovate.json`.
- `rebaseWhen: conflicted` in that rule is deliberate: with automerge the default rebases on every `main` commit, which restarts the checks and can hold the merge back for days.
- Avoid `rollout restart` on Flux deployments: a second rollout follows about 30 s later.
- Restart by hand after changing:
  - the NATS hub's leafnodes config: delete pod `nats-0`.
  - the zfs-localpv `zfs.bin` setting: delete the `openebs-zfs-localpv-node` pods in `openebs`.
- OpenTofu: edit `tofu/`; CI plans and applies on merge and fails a plan that deletes or replaces anything. Never apply a plan with `-/+` or destroys you did not intend.
- Ad hoc Velero backup: `velero backup create <name> --from-schedule daily-openebs`. A bare `backup create` copies no pod volumes.
- Some settings live only in app UIs, databases or hand-edited files (Jellyfin, the *arr apps, Lidarr plugins, Immich, AudioMuse-AI, Wolf on `geralt`) and are not in git. Do not change them blind. On PVCs (Velero-backed) the current values are:
  - Jellyfin `encoding.xml`: QSV, tone mapping on (VPP off), low-power H264/HEVC on, AV1 encode off.
  - Radarr/Sonarr: 2160p quality definitions max 120 MB/min, preferred 95. Profile "Playable" (id 7): custom formats HDR (-10000), Compact (+100; <= 20 GB movie, <= 7.5 GB episode), AI upscale (-10000); `cutoffFormatScore` 100. The cutoff group "2160p" must hold WEBDL/WEBRip/Bluray-2160p, else Bluray never upgrades.
  - qBittorrent: `max_active_torrents` 2, `dont_count_slow_torrents` on. Dead torrents and Lidarr import failures are cleared by hand (blocklist and re-search); there is no Cleanuparr or CronJob.
  - Lidarr metadata profiles: "Standard" (most artists) allows primary types Album, EP, Single, secondary Studio and Soundtrack (soundtrack singles such as game tie-ins), status Official; without Single/EP new singles never appear and are never searched. Most artists have `monitorNewItems: none`, so new singles are added unmonitored. The YouTube indexer has no RSS: a monitored single downloads only on a search.
  - Lidarr: the webhook "Beets" fires only on `onReleaseImport` and `onUpgrade` (else beets answers 400); run one `RescanFolder` at a time (`UNIQUE TrackFiles.Path`).

## Gotchas

NixOS:

- The zen-browser flake's package silently ignores `.override` arguments meant for `wrapFirefox`: `pkgs/zen-browser` calls `wrapFirefox` on its `unwrapped` itself. The prebuilt Zen reads native messaging hosts only from `~/.mozilla` and `/usr/lib/mozilla` (it ignores `MOZ_HOME`): link them into the latter with a tmpfiles rule, since `wrapFirefox`'s `nativeMessagingHosts` would create `~/.mozilla`.
- The `services.nats` module sets `settings.jetstream` itself: disable it with `lib.mkForce false`.
- nats-server 2.14.7 refuses `lame_duck_duration` under 30s. A leafnode remote has no allow list, only deny lists.
- Strings joined raw into a unit's `ExecStart` (e.g. `services.k3s.extraFlags`) go through systemd specifier expansion: write a literal `%` as `%%`.
- `networking.nftables.flushRuleset` is off globally (`networking.nix`), so a reload keeps the tables docker, libvirt, kube-proxy and tailscale create. Declare own rules through `networking.nftables.tables` (deleted and recreated on reload), never `ruleset`: it is loaded on top without deleting its tables, so its rules pile up on every reload.
- hypridle is started by Hyprland's own config (`pkgs/hyprland/config.lua`): change idle steps per host with `pkgs.hyprland.override {hypridle = pkgs.hypridle.override {...};}` as `programs.hyprland.package`. `services.hypridle` ends up enabled by the upstream modules and would start a second hypridle with the default package, so a host that overrides it also sets `services.hypridle.enable = lib.mkForce false`. `yenn` never suspends (it runs the agent services), only dims, locks and blanks.
- Fixed-output builds use the host's `/etc/resolv.conf`, which points at the systemd-resolved stub `127.0.0.53`: the `agents-loopback` table must keep accepting nixbld traffic to `127.0.0.53:53` before its loopback drop, or every download fails with "Could not resolve host".
- systemd-resolved prefers an mDNS scope for `*.local` over the catch-all `~.`: `wg0` on `yenn` needs its own `~cluster.local` route, else cluster names fail as soon as another interface has mDNS on.

`geralt`:

- Never hibernate (S4): a resumed image oopsed on modprobe and hung sshd until a hard reboot. Idle suspend uses S3.
- Harmless: the iwd segfault on resume and the Wolf xorg crash loop (status 11).
- Internet over Wi-Fi; `eth0` is a static cable link to `yenn` (`192.168.200.1`, yenn's end `192.168.200.2` on interface `geralt`, matched by the hub NIC's driver and USB ids), which Tailscale prefers when plugged in. `wake-geralt` on `yenn` sends Wake-on-LAN over it, so it needs the cable in. Tailnet down: `ssh -o HostKeyAlias=geralt maintenance@192.168.200.1` from `yenn` with the cable in.
- `/etc/wolf/cfg/config.toml` is owned by Wolf (the original is kept as `.orig`): re-check it after Wolf upgrades. `WOLF_SKIP_WAYLAND_SOCKET_WAIT=TRUE` is required (wolf#462).

`triss`:

- `/boot` is 98 MB and holds one generation (uncompressed 68 MiB arm64 kernel + ~20 MB xz initrd). systemd-boot deletes the old files before copying the new ones, so a kernel or initrd that outgrows the free space fails the install and leaves no bootable entry: check `df /boot` before kernel bumps. The FilesystemFull alert for it fires below 5 MiB free.

`regis` (8 GB, no swap, the k3s node with the ZFS volumes):

- A failed `regis` switch (and its rollback) restarts Garage, which backs the nix cache: CI jobs running at the same time lose the cache and fail or fall back to building. Re-run them after a failed deploy.
- No zram or swap: zram was tried and dropped as unreliable. Memory is kept in check by `host/regis/memory.nix` (ZFS ARC cap 1 GiB, earlyoom, kubelet `system-reserved` 2Gi and `memory.available` eviction, watchdog and panic-reboot sysctls). Garage (systemd `MemoryHigh` 1G, `MemoryMax` 1536M) and k3s run outside the pod budget.
- Keep heavy pods without node-pinned storage (audiomuse-ai) on `triss`. Check the sum of pod memory requests on regis before adding one: above the allocatable ~5.1 GiB new pods stay Pending.

Cluster:

- StorageClass `openebs-zfs` only works for pods on `regis` (the ZFS pool): a PVC of a pod pinned to `triss` uses `openebs-hostpath`.
- OpenEBS zfs-localpv refuses a second pod mount unless the ZFSVolume has `spec.shared: "yes"`. Set it through the StorageClass parameter `shared: "yes"`; StorageClass parameters are immutable, so recreate the StorageClass and patch the existing ZFSVolumes. `thinprovision: "no"` reserves the full PVC size.
- k3s `--vpn-auth=name=tailscale` runs `tailscale up --reset` on every start: use `joinKey=none` once logged in. To join: stop k3s, `tailscale up --auth-key=<single-use tagged key>`, start k3s.
- Velero schedules accept `CRON_TZ=`. fs-backup copies only the volumes of running pods.
- CNPG: the pre-backup `pg_dump -Fc` hook omits per-database `ALTER DATABASE ... SET` settings (Immich `vchordrq.probes`, `search_path`). Record them from `pg_db_role_setting` and re-apply them after a restore.
- Gateway API CRDs come from the upstream bundle in `gateway-api/`, not the Traefik chart: bump them before a Traefik release that needs newer ones. With a missing route CRD Traefik's Gateway provider hangs in cache sync while the pod stays Ready and the HelmRelease healthy, so curl a route after every Traefik bump.
- `proxy/networkpolicy.yaml` lists every Traefik container port: add a new or changed entrypoint port there too, or it is unreachable. The `internal` port (9443) accepts only the `wireguard` namespace; other pods use an app's Service directly.
- A passing readiness probe does not show that other pods can reach the pod: kube-router always accepts traffic from the pod's own node. Check with a request from another pod or node.
- Flux (server-side apply) cannot switch a live Deployment to `strategy.type: Recreate`: the defaulted `rollingUpdate` has no owner and stays, so the API rejects it and the whole Kustomization fails (`rollingUpdate: null` does not help). Use `RollingUpdate` with `maxSurge: 0`, `maxUnavailable: 1`, or delete the Deployment once. Likewise dropping `serviceAccountName` leaves the deprecated `serviceAccount` (pods keep the pruned SA): merge-patch both to null.
- `spec.clusterIP` is immutable: changing it (e.g. dns `10.43.0.53`) fails the Flux apply; delete the Service once, then reconcile.
- `bitwarden-sdk-server` is its own HelmRelease (>= 0.8.1), not the ESO chart's bundled subchart: the bundled 0.6.0 re-authenticated on every request and hit Bitwarden's 429 limit.
- Helm v4: before disabling a chart's own Gateway/GatewayClass, ship `helm.sh/resource-policy: keep` in a separate change (adding it in the same change deletes the resource).
- Matrix bridges (mautrix):
  - Wiping a bridge DB forgets the management room: use `!wa` or a fresh DM.
  - mautrix-meta login: the messenger.com cookies from "Copy as cURL".
  - Backfill only covers portals created after it was enabled. WhatsApp history comes only at device link: relink and wipe `/data/whatsapp.db*`.
  - Bump the images about monthly.
- DNS: kube-dns stays separate; edge/WireGuard clients use one dedicated CoreDNS (app `dns`: the home domain, `cluster.local`, Quad9 DoT upstream); `yenn` keeps its own systemd-resolved; MagicDNS serves only the tailnet hosts (`triss`, `regis`, `roach`, `geralt`).
- In pods, `pgrep -f` inside `kubectl exec ... sh -c` matches the `sh` itself: anchor the pattern. Copy files in with `kubectl cp`, not a heredoc into `kubectl exec -i`.
- beets: art jobs can hit the 1Gi memory limit (OOMKilled). ReplayGain runs only on import; backfill with `beet replaygain`.

Sessions:

- jw's NATS KV buckets live on yenn's nats container (`NATS_URL`, default `nats://127.0.0.1:4222`); with NATS down record commands fail and hooks only warn. jw tests must start their own nats-server (`tests/common/nats.rs`) and never use `Records::open()`/`NATS_URL`: on yenn a host `cargo test` otherwise writes into the live buckets. Run them with `NATS_URL=nats://127.0.0.1:1` to prove it. Trust `nix build .#jw` over a host `cargo test`: the Nix-wrapped `jj` forces its own `JJ_CONFIG`, so the tests' fake `jj stack` alias is bypassed and the real jj-upload fetches.
- jw's wrapper (`pkgs/jw/default.nix`) copies the binary of `pkgs/jw/unwrapped.nix` instead of linking it: jw starts its own units through the `jw` next to its executable, and a link would lead to the unwrapped one without `sessionsRoot` and `sandbox`.
- Only workers (`--agent`) run claude through `direnv exec .`, so they already have the dev shell env (`KUBECONFIG`): don't export it by hand. Sandboxed workers (`yenn`: jw built with `sandbox`, claude runs in an `agent-base` container) have no dev shell and no toolchains and mount only their clone, `/nix/store` (read-only) and the nix daemon socket, the knowledge file and its `topics/` (read-only), their claude config dir, their run dir (`XDG_RUNTIME_DIR`, mounted at the same path) and the `agent-relay` socket, and get the login token as an env var (not a mount); the network is outbound through pasta with `agent-egress-hook` rejecting private, tailnet, cluster and link-local ranges (only the internet is reachable), and DNS goes through pasta's forwarder only. Coordinators run without direnv, in `dontAsk` mode on the allow lists in `pkgs/claude/permissions.nix` and `pkgs/jw/claude/permissions.nix` and with no project settings (`--setting-sources user`: no project hooks, agents, skills, `.mcp.json` or `CLAUDE.md`). The sessions root is not on the direnv whitelist, so no host direnv ever loads an `.envrc` from a clone, which the container user could have written; `devenv.nix` edits need a session restart.
- Secrets reach worker containers only through the `agent-sandbox` loader (`secrets` arg: NAME -> file path), which reads the files and execs `podman run` with bare `-e NAME` between `agent-relay run` and podman. Rejected: podman secrets (a second plaintext copy plus per-session lifecycle) and exporting before `agent-relay run` (the relay and the job scripts of the jw it spawns would inherit them).
- Sandboxed coordinators (`jw agent --sandbox`) get the `agent-sandbox` `coordinatorSecrets` (e.g. `GH_TOKEN`) on top of `secrets`; workers never do. Their clones are as untrusted as worker clones: no host jj, git or direnv runs in them (reap and prune only remove them, once every MR is merged for a coordinator, or 7 days after done when it has none; `jw agent --agent` and `jw session take` for them run jj and git only inside offline `agent-sandbox` containers; poll checks their MRs on the forge but never the jj stack; the mate's allow list has no `jj` and no `cd`), and the container's state lives in `<state>/jw/workers/NAME` for both.
- Worker units are `jw-worker-NAME`; the compaction timer is `jw-compact-NAME-SEQ` (`jw worker compact`; threshold: context from 50k tokens, 2 min after the turn). Interactive sessions can't be compacted this way: `/compact` over the messaging socket arrives as plain text.
- jw workers (`--agent`, headless turns too) run in bypass mode; coordinators run in `dontAsk` mode on the allow lists in `pkgs/claude/permissions.nix` and `pkgs/jw/claude/permissions.nix`, and the mate (started without `--permission-mode`) on the one in `pkgs/claude-mate/settings.nix`. Anything not listed is denied without a prompt. Neither mode fires the PermissionRequest hook; `--ask-permissions` (workers only) is kept in the record as `ask_permissions` and a headless turn then runs `--permission-prompts none`. `skipDangerousModePermissionPrompt` in `pkgs/claude/settings.nix` stops a detached session blocking on bypass mode's one-time dialog. `crossSessionInbound = "accept"` there lets `jw msg` reach sessions: by default they hold peer messages that attest no sender permission mode (`jw msg` sends none) until the user approves each.
- A variant of `claude` with its own permissions uses `.override`, which replaces the list (`.extend` only adds). The mate's package is `claude-mate`: `pkgs.mate` is the MATE desktop. `claude-worker` keeps the permissions of `claude`, allow list included: coordinators run in `dontAsk` mode and need it.
- A dontAsk session (coordinator, mate) can't use `$AGENT_SESSION` in Bash (shell variables other than `$HOME` are denied): jw commands default to it themselves and briefs carry the name printed at session start. The coder's Bash only runs `nix build` and `nix flake check`, so a protocol that needs a worker to run any other command belongs in jw's runner or the coordinator.
- Claude `/resume` filters by cwd and sees only the one clone's own sessions: use `jw resume [repo]` to find a session.
- SendMessage cannot reach a just-started session: use `jw msg` or an event.
- An event's `type` is its NATS subject: route an event to a new consumer with a line in `pkgs/event-handlers/handlers` (exactly `<subject> <handler>`, no arguments), never by republishing it on another subject.
- `event-subscribe`'s durable consumer is named after the handler's basename and its `events.` subjects must not overlap within one handler (JetStream rejects overlapping filters and the runner then crash-loops); two handlers with the same basename would share one consumer.
- jw's `Record` keeps only the keys it declares: an older jw that writes a record drops newer keys.
- `jw msg` and reap's kill guard read Claude Code's undocumented `sessions/<pid>.json` (`messagingSocketPath`, `procStart`, `status`): if they break after a Claude Code bump, check that format first.
- In a jj repo without a remote `trunk()` resolves to `root()`, and `jj stack status` calls an empty stack merged. prune/reap only consider directories jw names itself (`s-*` sessions, `r-<repo>-<n>` reviews).
- Waiting for CI: `jw poll` sends a session `forge.pipeline_failed` and `forge.merged` for its MRs, never a passed pipeline. So after an upload a session ends its turn instead of waiting; it waits only when its next step needs the outcome (a deploy run, a green check to report), with `forge pr wait` / `forge run wait` in the foreground (Bash timeout 600000: the tool caps a command at 10 min, the default `--timeout` is 9 min), never in a background task or with `gh pr checks --watch` / `gh run watch` (the open turn holds queued messages and stalls the session). A coordinator waits one such call at most; longer waits (a deploy run, re-running on `timed_out`) go to a verifier worker.
- PR/MR title and description: change them with `jj describe`, then `jj upload`, which sends them to the forge. Text edited on the forge wins and overwrites the local description. Coordinators may run `forge pr edit` (not with `--base`); `gh pr edit` and `glab mr update` stay denied.
- Stalled children are reported to their supervisor (jw poll, session.stalled), never poked directly: a headless child gets a message only after its turn ends and one stuck in a tool call never reads it.
- A sandboxed session reaches jw records, events and dashboard only through `agent-relay`; policy lives in `authorize`.
- `jw agent` options go before the repo: before the first `--` any word starting with `-` is an error, so a prompt with such words is passed after `--` (scripts always pass it there).
