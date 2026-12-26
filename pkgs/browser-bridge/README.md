# browser-bridge

Zen extension plus a native messaging host (`browser-bridge-host`) that runs desktop actions for it. A message names its action; the host has one function per action.

| Action | What it does |
|--------|--------------|
| `status` | lists the jw sessions working on the open GitLab MR or GitHub PR (from the dashboard snapshot at `pkgs.dashboard.serverUrl`; the links open `dashboardPublicUrl`, by default the same) |
| `review` | "Review in nvim": `jw review <url>`, then `nvim` in the printed clone, in a new alacritty window started through `uwsm-app` from the browser's PATH (session environment, not the browser's); `DIRENV_CONFIG` is empty, so the MR's `.envrc` never runs |

- The button sits in the zen address bar on MR/PR pages and opens a popup with both actions.
- The review clone stays after nvim exits and the next review reuses it; delete its directory to remove it.
- The extension is unsigned: zen needs `xpinstall.signatures.required=false`.
- On `yenn`, `host/yenn/nikodem.nix` passes the force-install policy and the pref to `pkgs.zen-browser` and links the host's manifest into `/usr/lib/mozilla/native-messaging-hosts`.

## Zen outside Nix

1. Set `xpinstall.signatures.required` to `false` in `about:config`.
2. `nix build .#browser-bridge`, install `result/share/browser-bridge/browser-bridge.xpi` in `about:addons` (Install Add-on From File).
3. Copy `result/lib/mozilla/native-messaging-hosts/browser_bridge.json` to `~/.mozilla/native-messaging-hosts/` and set its `path` to a `browser-bridge-host` that exists on that machine.
