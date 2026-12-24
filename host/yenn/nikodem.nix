{
  config,
  lib,
  pkgs,
  ...
}: let
  projects = "/persist/data/home/nikodem/projects";
  sessions = "/persist/data/home/nikodem/sessions";
  generated = "/persist/generated/home/nikodem";
  bitwarden = "${generated}/bitwarden";
  gh = pkgs.gh.override {dataDir = "${generated}/gh";};
  glab = pkgs.glab.override {dataDir = "${generated}/glab";};
  claudeData = "${generated}/.local/share/claude";
  claude = pkgs.claude.extend {
    dataDir = claudeData;
    sessionsDir = sessions;
    knowledgeFile = "$HOME/omniverse/agents/AGENTS.md";
    headlessTokenFile = config.secrets.claude_code_oauth_token.path;
    settings.env.TM_FILE = agentTasks;
  };
  sandbox = pkgs.agent-sandbox.override {
    inherit claude;
    podman = config.virtualisation.podman.package;
    secrets.CLAUDE_CODE_OAUTH_TOKEN = config.secrets.claude_code_oauth_token.path;
    coordinatorSecrets.GH_TOKEN = config.secrets.github_coordinator_token.path;
  };
  jw = pkgs.jw.override {
    sessionsRoot = sessions;
    claudeConfigDir = claudeData;
    stateDir = "/persist/data/home/nikodem/jw";
    inherit sandbox;
  };
  agentTasks = "/home/nikodem/omniverse/agents/tasks.md";

  wake-geralt = pkgs.writeShellApplication {
    name = "wake-geralt";
    runtimeInputs = [pkgs.wakeonlan];
    text = "exec wakeonlan -i 192.168.200.3 b4:2e:99:a4:86:1c";
  };
in {
  imports = [
    ../features/optional/docker.nix
    ./persist.nix
  ];

  services.outlay.enable = true;

  environment = {
    systemPackages = [
      pkgs.antigravity-cli
      pkgs.jujutsu
      pkgs.zellij
      wake-geralt

      claude
      (pkgs.claude-mate.override {
        inherit claude;
        dataDir = "${generated}/.local/share/mate";
        stateDir = "${generated}/mate-state";
      })
      pkgs.agent-task
      pkgs.stay-awake
      pkgs.tm
      pkgs.jj-upload
      gh
      glab
      jw
      (pkgs.bitwarden-cli.override {dataDir = bitwarden;})
      pkgs.git

      pkgs.outlay
      pkgs.alacritty
      (pkgs.remmina.override {dataDir = "${generated}/remmina";})
      (pkgs.zen-browser.override {
        dataDir = "${generated}/zen";
        nativeMessagingHosts = [pkgs.browser-bridge];
        extraPolicies.ExtensionSettings."browser-bridge@nikodemmarek.github.io" = {
          installation_mode = "force_installed";
          install_url = "file://${pkgs.browser-bridge}/share/browser-bridge/browser-bridge.xpi";
        };
        extraPrefs = ''lockPref("xpinstall.signatures.required", false);'';
      })
      (pkgs.google-chrome.override {dataDir = "${generated}/google-chrome";})
      (pkgs.obsidian.override {dataDir = "${generated}/obsidian";})
      pkgs.ripgrep
      pkgs.eza
      pkgs.jq
      pkgs.zip
      pkgs.unzip
      pkgs.bottom
      pkgs.xxd
      pkgs.fd
      pkgs.bat
      pkgs.feh
      (pkgs.mpv.override {dataDir = "${generated}/mpv";})
      pkgs.tldr
      pkgs.ffmpeg
      pkgs.openssl
      pkgs.rnote
      (pkgs.zathura.override {dataDir = "${generated}/zathura";})
      pkgs.impala
      pkgs.bluetui
      pkgs.wiremix
      pkgs.yazi
      pkgs.nmap
      pkgs.openvpn
      pkgs.tcpdump
      pkgs.lsof
      pkgs.devenv
      pkgs.neovim
      pkgs.vscode-extensions.vadimcn.vscode-lldb.adapter
      (pkgs.libreoffice.override {dataDir = "${generated}/libreoffice";})
      (pkgs.lmstudio.override {dataDir = "${generated}/lmstudio";})

      (pkgs.prismlauncher.override {dataDir = "${generated}/prismlauncher";})
      (pkgs.heroic.override {dataDir = "${generated}/heroic";})
      (pkgs.moonlight-qt.override {dataDir = "${generated}/moonlight-qt";})
      pkgs.steam
      (pkgs.lutris.override {dataDir = "${generated}/lutris";})
      pkgs.wine
      pkgs.winetricks
    ];
    etc."opt/chrome/native-messaging-hosts/com.anthropic.claude_code_browser_extension.json".text = builtins.toJSON {
      name = "com.anthropic.claude_code_browser_extension";
      description = "Claude Code Browser Extension Native Host";
      path = "${pkgs.writeShellScript "claude-chrome-native-host" "exec ${claude}/bin/claude --chrome-native-host"}";
      type = "stdio";
      allowed_origins = ["chrome-extension://fcoeoabgfenejglbffodgkkbkcdhcgfn/"];
    };
    sessionVariables = {
      XDG_CACHE_HOME = "/persist/generated$HOME/.cache";
      _ZO_DATA_DIR = "/persist/generated$HOME/.local/share/zoxide";
      CARGO_HOME = "/persist/generated$HOME/cargo";
      NPM_CONFIG_CACHE = "/persist/generated$HOME/npm";
      DOCKER_CONFIG = "/persist/generated$HOME/docker";
      RUSTC_WRAPPER = "${pkgs.sccache}/bin/sccache";
      SCCACHE_CACHE_SIZE = "30G";
      TM_FILE = "$HOME/omniverse/tasks/tasks.md";
    };
    shellAliases = {
      l = "eza -la --icons --group-directories-first --git";
      lt = "eza -laT --icons --group-directories-first --git";
      n = "nvim";
      zj = "zellij";
    };
  };

  programs = {
    ssh.extraConfig = lib.mkAfter ''
      Match localuser nikodem
        UserKnownHostsFile ${generated}/.ssh/known_hosts
    '';
    fish = {
      enable = true;
      interactiveShellInit = ''
        function fish_user_key_bindings
          bind \cl 'clear; commandline -f repaint'
        end

        function fish_greeting
        end

        fish_vi_key_bindings
      '';
    };
    direnv = {
      enable = true;
      enableBashIntegration = true;
      enableFishIntegration = true;
      nix-direnv.enable = true;
      settings.whitelist.prefix = [projects];
    };
    zoxide = {
      enable = true;
      enableFishIntegration = true;
      enableBashIntegration = true;
    };
    starship = {
      enable = true;
      settings = builtins.fromTOML (builtins.readFile ./starship.toml);
    };
    hyprland = {
      enable = true;
      package = pkgs.hyprland.override {
        hypridle = pkgs.hypridle.override {suspend = false;};
      };
      withUWSM = true;
      portalPackage = pkgs.xdg-desktop-portal-hyprland;
      xwayland.enable = true;
    };
    hyprlock.enable = true;
  };

  xdg.mime.defaultApplications = lib.genAttrs [
    "x-scheme-handler/http"
    "x-scheme-handler/https"
    "x-scheme-handler/chrome"
    "text/html"
    "application/x-extension-htm"
    "application/x-extension-html"
    "application/x-extension-shtml"
    "application/xhtml+xml"
    "application/x-extension-xhtml"
    "application/x-extension-xht"
  ] (_: "zen.desktop");

  secrets = {
    users_nikodem_ssh_id_ed25519 = {
      owner = "nikodem";
      group = "users";
      path = "/home/nikodem/.ssh/id_ed25519";
    };
    claude_code_oauth_token = {
      owner = "nikodem";
      group = "users";
    };
    github_coordinator_token = {
      owner = "nikodem";
      group = "users";
    };
    github_read_token = {
      owner = "nikodem";
      group = "users";
    };
  };
  systemd = {
    tmpfiles.rules = [
      "d ${projects} 0755 nikodem users -"
      "d ${sessions} 0755 nikodem users -"
      "d ${bitwarden} 0700 nikodem users -"
      "d /home/nikodem/.ssh 0700 nikodem users -"
      "d ${generated}/.ssh 0700 nikodem users -"
      "L+ /home/nikodem/.ssh/id_ed25519.pub 0400 nikodem users - ${./user_nikodem_ssh_id_ed25519.pub}"
    ];
    user.services = {
      event-handlers.environment.TM_FILE = agentTasks;
      dashboard-feed.environment.TM_FILE = agentTasks;
    };
  };

  services = {
    agents = {
      enable = true;
      user = "nikodem";
      ghPackage = gh;
      glabPackage = glab;
      reviewRequestsPackage = pkgs.review-requests.override {dataDir = "${generated}/review-requests";};
      jwPackage = jw;
      forgeHosts = ["github.com"];
      githubReadTokenFile = config.secrets.github_read_token.path;
      natsLeafnode = true;
      dashboardServer = "dashboard.dashboard.svc.cluster.local:4388";
    };
    hypridle.enable = lib.mkForce false;
  };
}
