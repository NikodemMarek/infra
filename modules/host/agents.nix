{
  pkgs,
  lib,
  config,
  ...
}: let
  cfg = config.services.agents;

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
    description = "User whose rootless podman runs the nats-server and plan-review containers";
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = cfg.ntfyUrl == null || cfg.ntfyTokenFile != null;
        message = "services.agents.ntfyUrl needs services.agents.ntfyTokenFile to publish to the ntfy server.";
      }
    ];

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
      containers = {
        nats = {
          imageStream = units.images.nats;
          image = units.imageRef units.images.nats;
          cmd = ["--name" config.networking.hostName];
          volumes = ["nats:/data"];
          networks = ["host"];
          podman.user = cfg.user;
        };
        plan-review = {
          imageStream = units.images.plan-review;
          image = units.imageRef units.images.plan-review;
          volumes = ["plan-review:/state"];
          networks = ["host"];
          podman.user = cfg.user;
        };
      };
    };

    systemd.user = {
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
          })
        units.services;

      timers = lib.mapAttrs (_: unit: common unit // {timerConfig = unit.Timer;}) units.timers;
    };
  };
}
