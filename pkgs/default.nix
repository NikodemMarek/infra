# Applied as the `additions` overlay (last, see flake.nix) with the final package
# set (it refers to its own attrs) and the previous one as `prev`.
#
# The wrapped packages shadow the nixpkgs ones, so `pkgs.zellij` etc. are the
# wrapped versions. Each wrapper gets its upstream package from `prev`, passed
# explicitly under its own name (callPackage would inject the wrapped one and
# recurse).
{
  pkgs,
  prev,
}: {
  zellij = pkgs.callPackage ./zellij {inherit (prev) zellij;};
  hyprland = pkgs.callPackage ./hyprland {inherit (prev) hyprland;};
  hyprlock = pkgs.callPackage ./hyprlock {inherit (prev) hyprlock;};
  hypridle = pkgs.callPackage ./hypridle {inherit (prev) hypridle;};
  hyprpaper = pkgs.callPackage ./hyprpaper {inherit (prev) hyprpaper;};
  rofi = pkgs.callPackage ./rofi {inherit (prev) rofi;};
  dunst = pkgs.callPackage ./dunst {inherit (prev) dunst;};
  jujutsu = pkgs.callPackage ./jujutsu {inherit (prev) jujutsu;};
  waybar = pkgs.callPackage ./waybar {inherit (prev) waybar;};
  quickshell = pkgs.callPackage ./quickshell {inherit (prev) quickshell;};
  kanshi = pkgs.callPackage ./kanshi {inherit (prev) kanshi;};
  obsidian = pkgs.callPackage ./obsidian {inherit (prev) obsidian;};
  zen-browser = pkgs.callPackage ./zen-browser {inherit (prev) zen-browser;};
  heroic = pkgs.callPackage ./heroic {inherit (prev) heroic;};
  moonlight-qt = pkgs.callPackage ./moonlight-qt {inherit (prev) moonlight-qt;};
  prismlauncher = pkgs.callPackage ./prismlauncher {inherit (prev) prismlauncher;};
  glab = pkgs.callPackage ./glab {inherit (prev) glab;};
  gh = pkgs.callPackage ./gh {inherit (prev) gh;};
  # No nixpkgs `claude` (it wraps `claude-code`). The nulls pin the "use the
  # bundled default" arguments so a same-named top-level package (e.g. `skills`)
  # is never auto-injected by callPackage.
  claude = pkgs.callPackage ./claude {
    instructions = null;
    agents = null;
    skills = null;
    settings = null;
  };

  # Standalone tools. claude takes claude-hooks, claude-statusline
  # and jj-upload from the package set, so overrides of them propagate.
  # jj-upload needs the upstream jj: the wrapped one bundles jj-upload (recursion).
  jj-upload = pkgs.callPackage ./jj-upload {inherit (prev) jujutsu;};
  jw = pkgs.callPackage ./jw {inherit (prev) jujutsu;};
  plan-review = pkgs.callPackage ./plan-review {};
  plan-review-image = pkgs.callPackage ./plan-review/image.nix {};
  nats-server-image = pkgs.callPackage ./nats-server/image.nix {};
  forge = pkgs.callPackage ./forge {inherit (prev) jujutsu;};
  jail = pkgs.callPackage ./jail {};
  bitwarden-cli = pkgs.callPackage ./bitwarden-cli {inherit (prev) bitwarden-cli;};
  bws = pkgs.callPackage ./bws {};
  bws-project = pkgs.callPackage ./bws-project {};
  secrets-build = pkgs.callPackage ./secrets-build {};
  infra-tofu = pkgs.callPackage ./infra-tofu {};
  tofu-bootstrap = pkgs.callPackage ./tofu-bootstrap {};
  wallpaper = pkgs.callPackage ./wallpaper {};
  dictate = pkgs.callPackage ./dictate {};
  dictate-type = pkgs.callPackage ./dictate-type {};
  agent-skills = pkgs.callPackage ./agent-skills {};
  claude-hooks = pkgs.callPackage ./claude-hooks {};
  claude-statusline = pkgs.callPackage ./claude-statusline {};
  matrix-inbox = pkgs.callPackage ./matrix-inbox {};
  agent-task = pkgs.callPackage ./agent-task {};
  stay-awake = pkgs.callPackage ./stay-awake {};
  event-bus = pkgs.callPackage ./event-bus {};
  matrix-gateway = pkgs.callPackage ./matrix-gateway {};
  tm = pkgs.callPackage ./tm {};
  matrix-gateway-image = pkgs.callPackage ./matrix-gateway/image.nix {};

  event-handlers = pkgs.callPackage ./event-handlers {};
}
