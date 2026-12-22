{
  pkgs,
  lib,
  config,
  ...
}: let
  cfg = config.services.agents;

  hostPath = "${config.home.profileDirectory}/bin:%h/.local/bin:/usr/local/bin:/usr/bin:/bin";

  units = import ../agents/units.nix {
    inherit pkgs lib cfg hostPath;
  };

  podman = lib.getExe config.services.podman.package;

  loadImage = image:
    pkgs.writeShellScript "load-${image.imageName}-image" ''
      ${podman} image exists ${units.imageRef image} || ${image} | ${podman} load
    '';

  services =
    lib.mapAttrs (_: unit:
      unit
      // {
        Service =
          unit.Service
          // lib.optionalAttrs (unit.Service ? Environment) {
            Environment = lib.mapAttrsToList (k: v: "${k}=${v}") unit.Service.Environment;
          };
      })
    units.services;

  podmanPath = "${lib.makeBinPath [config.services.podman.package]}:${hostPath}";
in {
  imports = [../agents/options.nix];

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = cfg.ntfyUrl == null || cfg.ntfyTokenFile != null;
        message = "services.agents.ntfyUrl needs services.agents.ntfyTokenFile to publish to the ntfy server.";
      }
    ];

    home.packages = units.packages;

    services.podman = {
      enable = true;
      containers = {
        nats = {
          image = units.imageRef units.images.nats;
          exec = "--name %H";
          volumes = ["nats:/data"];
          network = "host";
          extraConfig.Service = {
            ExecStartPre = "${loadImage units.images.nats}";
            Environment.PATH = podmanPath;
          };
        };
        plan-review = {
          image = units.imageRef units.images.plan-review;
          volumes = ["plan-review:/state"];
          network = "host";
          extraConfig.Service = {
            ExecStartPre = "${loadImage units.images.plan-review}";
            Environment.PATH = podmanPath;
          };
        };
      };
    };

    systemd.user = {
      inherit (units) sockets timers;

      services = lib.mkMerge [
        services
        {
          event-handlers.Unit = {
            After = ["podman-nats.service"];
            Wants = ["podman-nats.service"];
          };
        }
      ];
    };
  };
}
