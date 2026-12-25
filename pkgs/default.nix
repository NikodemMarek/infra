{
  pkgs,
  prev,
  nixvim,
}: {
  neovim = pkgs.callPackage ./neovim {inherit nixvim;};
  zellij = pkgs.callPackage ./zellij {inherit (prev) zellij;};
  hyprland = pkgs.callPackage ./hyprland {inherit (prev) hyprland;};
  hyprlock = pkgs.callPackage ./hyprlock {inherit (prev) hyprlock;};
  hypridle = pkgs.callPackage ./hypridle {inherit (prev) hypridle;};
  hyprpaper = pkgs.callPackage ./hyprpaper {inherit (prev) hyprpaper;};
  rofi = pkgs.callPackage ./rofi {inherit (prev) rofi;};
  dunst = pkgs.callPackage ./dunst {inherit (prev) dunst;};
  jujutsu = pkgs.callPackage ./jujutsu {inherit (prev) jujutsu;};
  quickshell = pkgs.callPackage ./quickshell {inherit (prev) quickshell;};
  obsidian = pkgs.callPackage ./obsidian {inherit (prev) obsidian;};
  zen-browser = pkgs.callPackage ./zen-browser {inherit (prev) zen-browser;};
  google-chrome = pkgs.callPackage ./google-chrome {inherit (prev) google-chrome;};
  heroic = pkgs.callPackage ./heroic {inherit (prev) heroic;};
  moonlight-qt = pkgs.callPackage ./moonlight-qt {inherit (prev) moonlight-qt;};
  lmstudio = pkgs.callPackage ./lmstudio {inherit (prev) lmstudio;};
  remmina = pkgs.callPackage ./remmina {inherit (prev) remmina;};
  lutris = pkgs.callPackage ./lutris {inherit (prev) lutris;};
  libreoffice = pkgs.callPackage ./libreoffice {inherit (prev) libreoffice;};
  zathura = pkgs.callPackage ./zathura {inherit (prev) zathura;};
  mpv = pkgs.callPackage ./mpv {inherit (prev) mpv;};
  prismlauncher = pkgs.callPackage ./prismlauncher {inherit (prev) prismlauncher;};
  glab = pkgs.callPackage ./glab {inherit (prev) glab;};
  gh = pkgs.callPackage ./gh {inherit (prev) gh;};
  claude-code = pkgs.callPackage ./claude-code {inherit (prev) claude-code;};
  claude = pkgs.callPackage ./claude {
    inherit (prev) jujutsu;
    instructions = null;
    agents = null;
    skills = null;
    settings = null;
  };
  claude-mate = pkgs.callPackage ./claude-mate {};
  claude-worker = pkgs.callPackage ./claude-worker {};

  jj-upload = pkgs.callPackage ./jj-upload {inherit (prev) jujutsu;};
  jw = pkgs.callPackage ./jw {inherit (prev) jujutsu;};
  agent-relay = pkgs.callPackage ./agent-relay {};
  dashboard = pkgs.callPackage ./dashboard {};
  dashboard-feed = pkgs.callPackage ./dashboard-feed {};
  dashboard-image = pkgs.callPackage ./dashboard/image.nix {};
  nats-server-image = pkgs.callPackage ./nats-server/image.nix {};
  forge = pkgs.callPackage ./forge {inherit (prev) jujutsu;};
  review-requests = pkgs.callPackage ./review-requests {};
  limit-resume = pkgs.callPackage ./limit-resume {};
  vault-sync = pkgs.callPackage ./vault-sync {};
  jail = pkgs.callPackage ./jail {};
  bitwarden-cli = pkgs.callPackage ./bitwarden-cli {inherit (prev) bitwarden-cli;};
  bws = pkgs.callPackage ./bws {};
  bws-project = pkgs.callPackage ./bws-project {};
  secrets-build = pkgs.callPackage ./secrets-build {};
  infra-tofu = pkgs.callPackage ./infra-tofu {};
  wallpaper = pkgs.callPackage ./wallpaper {};
  dictate = pkgs.callPackage ./dictate {};
  dictate-type = pkgs.callPackage ./dictate-type {};
  agent-skills = pkgs.callPackage ./agent-skills {};
  claude-hooks = pkgs.callPackage ./claude-hooks {};
  claude-statusline = pkgs.callPackage ./claude-statusline {};
  matrix-inbox = pkgs.callPackage ./matrix-inbox {};
  agent-task = pkgs.callPackage ./agent-task {};
  browser-bridge = pkgs.callPackage ./browser-bridge {};
  stay-awake = pkgs.callPackage ./stay-awake {};
  event-bus = pkgs.callPackage ./event-bus {};
  matrix-gateway = pkgs.callPackage ./matrix-gateway {};
  tm = pkgs.callPackage ./tm {};
  matrix-gateway-image = pkgs.callPackage ./matrix-gateway/image.nix {};
  agent-base-image = pkgs.callPackage ./agent-base/image.nix {};
  agent-egress-hook = pkgs.callPackage ./agent-base/egress.nix {};
  agent-sandbox = pkgs.callPackage ./agent-base/sandbox.nix {};

  event-handlers = pkgs.callPackage ./event-handlers {};
}
