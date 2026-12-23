{
  config,
  lib,
  pkgs,
  ...
}: let
  vault-sync = pkgs.vault-sync.override {device = config.networking.hostName;};

  notify = pkgs.writeShellApplication {
    name = "vault-sync-notify";
    runtimeInputs = [pkgs.coreutils pkgs.git pkgs.jq pkgs.event-bus];
    text = ''
      notified=.git/vault-sync-notified
      stops=$(git for-each-ref --format='%(refname:lstrip=2): %(raw)' refs/stopped)

      [[ $stops != "$(cat "$notified" 2>/dev/null)" ]] || exit 0

      if [[ -n $stops ]]; then
        jq -n --arg host ${config.networking.hostName} --arg body "$stops" \
          '{host: $host, title: "Vault sync stopped", body: $body}' |
          event-pub backup.vault_sync_stopped
      fi
      printf '%s' "$stops" >"$notified"
    '';
  };
in {
  environment.systemPackages = [vault-sync];

  programs.ssh.extraConfig = ''
    Host git.omniverse.svc.cluster.local
      User yenn
      ConnectTimeout 10
      ServerAliveInterval 15
      StrictHostKeyChecking accept-new
  '';

  systemd.user = {
    services.vault-sync = {
      description = "Sync the vault with the git server";
      restartIfChanged = false;
      unitConfig = {
        ConditionUser = "nikodem";
        ConditionPathExists = "%h/omniverse/.git/vault-sync-enabled";
      };
      serviceConfig = {
        Type = "oneshot";
        WorkingDirectory = "%h/omniverse";
        ExecStart = lib.getExe vault-sync;
        ExecStopPost = lib.getExe notify;
        TimeoutStartSec = "30min";
      };
    };
    timers.vault-sync = {
      wantedBy = ["timers.target"];
      timerConfig.OnCalendar = "*:0/2";
    };
  };
}
