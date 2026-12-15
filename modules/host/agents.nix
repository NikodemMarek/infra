{
  pkgs,
  lib,
  config,
  ...
}: let
  cfg = config.services.agents;

  units = import ../agents/units.nix {
    inherit pkgs lib cfg;
    hostPath = "/run/wrappers/bin:/etc/profiles/per-user/%u/bin:/run/current-system/sw/bin";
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
    environment.systemPackages = units.packages;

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
      sockets = lib.mapAttrs (_: unit: common unit // {socketConfig = unit.Socket;}) units.sockets;

      services = lib.mapAttrs (_: unit: let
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
