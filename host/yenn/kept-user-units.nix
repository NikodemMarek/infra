{lib, ...}: let
  definedByModules = [
    "filter-chain"
    "obex"
    "outlay"
    "pipewire"
    "pipewire-pulse"
    "podman"
    "ssh-agent"
    "wireplumber"
  ];

  shippedByPackages = [
    "colord-session"
    "dconf"
    "fumon"
    "mpris-proxy"
    "podman-kube@"
    "podman-restart"
    "speech-dispatcher"
    "systemd-nspawn@"
    "systemd-vmspawn@"
    "wayland-session-waitenv"
    "wayland-wm-app-daemon"
    "wireplumber@"
    "xdg-desktop-portal"
    "xdg-desktop-portal-gtk"
    "xdg-desktop-portal-hyprland"
    "xdg-document-portal"
    "xdg-permission-store"
  ];
in {
  systemd.user = {
    services = lib.genAttrs definedByModules (_: {restartIfChanged = false;});

    units = lib.listToAttrs (map (name:
        lib.nameValuePair "${name}.service" {
          overrideStrategy = "asDropin";
          text = ''
            [Service]
            X-RestartIfChanged=false
          '';
        })
      shippedByPackages);
  };
}
