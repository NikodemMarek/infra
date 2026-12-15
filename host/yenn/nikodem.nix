{
  config,
  lib,
  pkgs,
  inputs,
  outputs,
  ...
}: let
  projects = "/persist/data/home/nikodem/projects";
  generated = "/persist/generated/home/nikodem";
  bitwarden = "${generated}/bitwarden";
  gh = pkgs.gh.override {dataDir = "${generated}/gh";};
  glab = pkgs.glab.override {dataDir = "${generated}/glab";};
  agentTasks = "/home/nikodem/omniverse/tasks/ai-tasks.md";

  wake-geralt = pkgs.writeShellApplication {
    name = "wake-geralt";
    runtimeInputs = [pkgs.wakeonlan];
    text = "exec wakeonlan -i 192.168.200.3 b4:2e:99:a4:86:1c";
  };
in {
  imports = [
    inputs.home-manager.nixosModules.home-manager
    ../features/optional/syncthing.nix
    ../features/optional/docker.nix
    ./persist.nix
    ./agent-servers.nix
  ];

  services.outlay.enable = true;

  environment = {
    systemPackages = [
      pkgs.antigravity-cli
      pkgs.zellij
      wake-geralt

      pkgs.stay-awake
      gh
      glab
      (pkgs.bitwarden-cli.override {dataDir = bitwarden;})
      pkgs.git

      pkgs.outlay
      pkgs.alacritty
      pkgs.remmina
      (pkgs.zen-browser.override {
        dataDir = "${generated}/zen";
        nativeMessagingHosts = [pkgs.browser-bridge];
        extraPolicies.ExtensionSettings."browser-bridge@nikodemmarek.github.io" = {
          installation_mode = "force_installed";
          install_url = "file://${pkgs.browser-bridge}/share/browser-bridge/browser-bridge.xpi";
        };
        extraPrefs = ''lockPref("xpinstall.signatures.required", false);'';
      })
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
      pkgs.mpv
      pkgs.tldr
      pkgs.ffmpeg
      pkgs.openssl
      pkgs.rnote
      pkgs.zathura
      pkgs.kooha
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
      pkgs.opencode
      pkgs.libreoffice
      pkgs.lmstudio

      (pkgs.prismlauncher.override {dataDir = "${generated}/prismlauncher";})
      (pkgs.heroic.override {dataDir = "${generated}/heroic";})
      (pkgs.moonlight-qt.override {dataDir = "${generated}/moonlight-qt";})
      pkgs.steam
      pkgs.lutris
      pkgs.wine
      pkgs.winetricks
    ];
    sessionVariables = {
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
  };
  systemd = {
    tmpfiles.rules = [
      "d ${projects} 0755 nikodem users -"
      "d ${bitwarden} 0700 nikodem users -"
      "d /home/nikodem/.ssh 0700 nikodem users -"
      "L+ /home/nikodem/.ssh/id_ed25519.pub 0400 nikodem users - ${./user_nikodem_ssh_id_ed25519.pub}"
    ];
    services.home-manager-nikodem.before = ["user@${toString config.users.users.nikodem.uid}.service"];
  };

  stylix.homeManagerIntegration.autoImport = false;

  home-manager = {
    useGlobalPkgs = true;
    useUserPackages = true;
    users.nikodem = {
      imports = [outputs.homeModules.agents];

      home.stateVersion = "26.05";

      services.agents = {
        projectsDir = projects;
        tmFile = agentTasks;
        claudePackage = pkgs.claude.extend {
          knowledgeFile = "$HOME/omniverse/agents/AGENTS.md";
          headlessTokenFile = config.secrets.claude_code_oauth_token.path;
        };
        reviewRequestsPackage = pkgs.review-requests.override {dataDir = "${generated}/review-requests";};
        forgeHosts = ["github.com"];
      };

      systemd.user.services.event-handlers.Service.Environment = ["PATH=/run/wrappers/bin:/etc/profiles/per-user/%u/bin:/run/current-system/sw/bin"];
    };
  };

  services = {
    hypridle.enable = lib.mkForce false;
    syncthing.user = "nikodem";
  };
}
