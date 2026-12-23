{
  pkgs,
  lib,
  config,
  ...
}: let
  cfg = config.services.agents;
  proxiesDashboard = cfg.dashboardServer != null;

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
    description = "User whose rootless podman runs the nats-server container, and the dashboard container when dashboardServer is unset";
  };

  options.services.agents.dashboardServer = lib.mkOption {
    type = lib.types.nullOr lib.types.str;
    default = null;
    description = "host:port of the dashboard server in the cluster; when set, 127.0.0.1:4388 forwards there instead of running the local container";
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
        // lib.optionalAttrs (!proxiesDashboard) {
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
      sockets.dashboard-proxy = lib.mkIf proxiesDashboard {
        description = "Local address of the cluster dashboard server";
        listenStreams = ["127.0.0.1:4388"];
        wantedBy = ["sockets.target"];
      };

      services.dashboard-proxy = lib.mkIf proxiesDashboard {
        description = "Forward the local dashboard address to the cluster";
        after = ["network-online.target"];
        wants = ["network-online.target"];
        serviceConfig = {
          ExecStart = "${config.systemd.package}/lib/systemd/systemd-socket-proxyd ${cfg.dashboardServer}";
          DynamicUser = true;
        };
      };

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
