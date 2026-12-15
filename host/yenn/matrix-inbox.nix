{
  config,
  lib,
  pkgs,
  ...
}: let
  handlers = pkgs.writeText "matrix-inbox-handlers" ''
    matrix.command.${config.networking.hostName} ${pkgs.matrix-inbox}/bin/matrix-inbox-command
  '';
in {
  home-manager.users.nikodem.systemd.user.services.matrix-inbox = {
    Unit = {
      Description = "Run signed commands from the matrix-gateway";
      StartLimitIntervalSec = 0;
    };
    Service = {
      ExecStart = lib.getExe (pkgs.event-handlers.override {inherit handlers;});
      Environment = config.home-manager.users.nikodem.systemd.user.services.event-handlers.Service.Environment;
      Restart = "always";
      RestartSec = 2;
      KillMode = "process";
    };
    Install.WantedBy = ["default.target"];
  };
}
