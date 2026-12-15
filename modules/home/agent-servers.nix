{pkgs, ...}: {
  systemd.user.services = {
    nats = {
      Unit.Description = "NATS server (local only)";
      Service = {
        ExecStart = "${pkgs.nats-server}/bin/nats-server -c ${../../pkgs/nats-server/nats.conf} -sd %S/nats";
        StateDirectory = "nats";
        Restart = "on-failure";
      };
      Install.WantedBy = ["default.target"];
    };

    plan-review = {
      Unit.Description = "plan-review server (127.0.0.1:4388)";
      Service = {
        ExecStart = "${pkgs.plan-review}/bin/plan-review serve";
        StateDirectory = "plan-review";
        Environment = [
          "HOME=%S/plan-review"
          "XDG_CONFIG_HOME=%S/plan-review"
          "XDG_STATE_HOME=%S/plan-review"
        ];
        Restart = "on-failure";
      };
      Install.WantedBy = ["default.target"];
    };

    event-handlers.Unit = {
      After = ["nats.service"];
      Wants = ["nats.service"];
    };
  };
}
