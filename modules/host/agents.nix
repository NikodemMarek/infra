{
  pkgs,
  lib,
  config,
  ...
}: let
  cfg = config.services.agents;
  runsDashboard = lib.hasPrefix "http://127.0.0.1:" pkgs.dashboard.serverUrl;

  hostPath = "/run/wrappers/bin:/etc/profiles/per-user/%u/bin:/run/current-system/sw/bin";

  units = import ../agents/units.nix {
    inherit pkgs lib cfg hostPath;
  };

  common = unit: {
    description = unit.Unit.Description or "";
    unitConfig = removeAttrs (unit.Unit or {}) ["Description"];
    wantedBy = unit.Install.WantedBy or [];
  };
in {
  imports = [../agents/options.nix];

  options.services.agents.user = lib.mkOption {
    type = lib.types.str;
    description = "User whose rootless podman runs the nats-server container, and the dashboard container when the dashboard package points at 127.0.0.1";
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = units.packages;

    networking.nftables.tables.agents-loopback = {
      family = "inet";
      content = ''
        chain output {
          type filter hook output priority 0; policy accept;
          oifname "lo" meta skgid ${toString config.ids.gids.nixbld} ip daddr 127.0.0.53 meta l4proto { udp, tcp } th dport 53 accept
          oifname "lo" meta skgid ${toString config.ids.gids.nixbld} drop comment "Fixed-output builds must not reach loopback services"
        }
      '';
    };

    virtualisation.oci-containers = {
      backend = "podman";
      containers =
        {
          nats = {
            imageStream = units.images.nats;
            image = units.imageRef units.images.nats;
            cmd = ["--name" config.networking.hostName];
            volumes = ["nats:/data"];
            networks = ["host"];
            podman.user = cfg.user;
          };
        }
        // lib.optionalAttrs runsDashboard {
          dashboard = {
            imageStream = units.images.dashboard;
            image = units.imageRef units.images.dashboard;
            volumes = ["dashboard:/state"];
            networks = ["host"];
            podman.user = cfg.user;
          };
        };
    };

    systemd = {
      user = {
        settings.Manager.DefaultEnvironment = "PATH=${lib.replaceStrings ["%u"] [cfg.user] hostPath}";

        sockets = lib.mapAttrs (_: unit: common unit // {socketConfig = unit.Socket;}) units.sockets;

        services =
          lib.mapAttrs (_: unit: let
            env = unit.Service.Environment or {};
          in
            common unit
            // {
              environment = env // lib.optionalAttrs (env ? PATH) {PATH = lib.mkForce env.PATH;};
              serviceConfig = removeAttrs unit.Service ["Environment"];
              restartIfChanged = unit.Unit.X-SwitchMethod or null != "keep-old";
            })
          units.services;

        timers = lib.mapAttrs (_: unit: common unit // {timerConfig = unit.Timer;}) units.timers;
      };
    };
  };
}
