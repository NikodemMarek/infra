{
  pkgs,
  lib,
  cfg,
  hostPath,
}: let
  shpoolConfig = pkgs.writeText "shpool.toml" ''
    prompt_prefix = ""
  '';

  hasForge = cfg.forgeHosts != [];

  pathEnv = bin: "${lib.makeBinPath bin}:${hostPath}";

  withGithubReadToken = pkgs.writeShellScript "with-github-read-token" ''
    GH_TOKEN=$(< ${lib.escapeShellArg cfg.githubReadTokenFile})
    export GH_TOKEN
    exec "$@"
  '';

  forgeCommand = command:
    if cfg.githubReadTokenFile == null
    then command
    else "${withGithubReadToken} ${command}";
in {
  imageRef = image: "${image.imageName}:${image.imageTag}";

  images = {
    nats = pkgs.nats-server-image.override {withLeafnode = cfg.natsLeafnode;};
    dashboard = pkgs.dashboard-image;
  };

  packages = [pkgs.shpool pkgs.natscli pkgs.dashboard];

  sockets.shpool = {
    Unit = {
      Description = "Shpool session daemon socket";
      X-SwitchMethod = "keep-old";
    };
    Socket = {
      ListenStream = "%t/shpool/shpool.socket";
      SocketMode = "0600";
    };
    Install.WantedBy = ["sockets.target"];
  };

  services =
    {
      shpool = {
        Unit = {
          Description = "Shpool session daemon";
          Requires = ["shpool.socket"];
          X-SwitchMethod = "keep-old";
        };
        Service = {
          ExecStart = "${pkgs.shpool}/bin/shpool --config-file ${shpoolConfig} daemon";
          KillMode = "mixed";
          TimeoutStopSec = "2s";
          SendSIGHUP = true;
        };
      };

      event-handlers = {
        Unit = {
          Description = "Event handlers (NATS subscribers)";
          After = ["graphical-session.target"];
          StartLimitIntervalSec = 0;
        };
        Service = {
          Environment = {
            PATH = hostPath;
            SSH_AUTH_SOCK = cfg.sshAuthSock;
          };
          ExecStart = lib.getExe pkgs.event-handlers;
          Restart = "always";
          RestartSec = 2;
          KillMode = "process";
        };
        Install.WantedBy = ["default.target"];
      };

      dashboard-follow = {
        Unit.Description = "Publish the events queued by the dashboard server on the local event bus";
        Service = {
          ExecStart = "${pkgs.dashboard}/bin/dashboard follow";
          Restart = "always";
          RestartSec = 5;
        };
        Install.WantedBy = ["default.target"];
      };

      jw-reap = {
        Unit = {
          Description = "Publish MR activity and stalls of agent sessions, stop finished or long-idle ones and remove the clones whose work is safe";
          X-SwitchMethod = "keep-old";
        };
        Service = {
          Type = "oneshot";
          Environment = {
            PATH = pathEnv [
              cfg.jwPackage
              cfg.ghPackage
              cfg.glabPackage
              pkgs.jujutsu
              pkgs.git
              pkgs.openssh
            ];
            SSH_AUTH_SOCK = cfg.sshAuthSock;
          };
          ExecStart = [
            "-${forgeCommand "${cfg.jwPackage}/bin/jw poll"}"
            (forgeCommand "${cfg.jwPackage}/bin/jw reap")
          ];
          TimeoutStartSec = "20min";
        };
      };

      limit-resume = {
        Unit = {
          Description = "Send continue to sessions whose turn ended on the usage limit once it has reset";
          X-SwitchMethod = "keep-old";
        };
        Service = {
          Type = "oneshot";
          Environment.PATH = pathEnv [cfg.jwPackage];
          ExecStart = lib.getExe pkgs.limit-resume;
        };
      };
    }
    // lib.optionalAttrs hasForge {
      review-requests = {
        Unit = {
          Description = "Publish a review_requested event for merge/pull requests newly waiting for the user's review";
          X-SwitchMethod = "keep-old";
        };
        Service = {
          Type = "oneshot";
          Environment.PATH = pathEnv [
            cfg.ghPackage
            cfg.glabPackage
          ];
          ExecStart = forgeCommand "${cfg.reviewRequestsPackage}/bin/review-requests ${lib.escapeShellArgs cfg.reviewRequestsArgs}";
          StateDirectory = "review-requests";
        };
      };

      dashboard-feed = {
        Unit.Description = "Post snapshots of sessions, merge requests, to-dos and usage to the dashboard";
        Service = {
          Environment.PATH = pathEnv [
            cfg.jwPackage
            cfg.ghPackage
            cfg.glabPackage
          ];
          ExecStart = forgeCommand "${pkgs.dashboard-feed}/bin/dashboard-feed ${lib.escapeShellArgs (["--server" pkgs.dashboard.serverUrl] ++ lib.concatMap (host: ["--host" host]) cfg.forgeHosts)}";
          Restart = "always";
          RestartSec = 5;
        };
        Install.WantedBy = ["default.target"];
      };
    };

  timers =
    {
      jw-reap = {
        Timer = {
          OnCalendar = "*:0/3";
          Persistent = true;
        };
        Install.WantedBy = ["timers.target"];
      };

      limit-resume = {
        Timer = {
          OnCalendar = "*:*";
          Persistent = true;
        };
        Install.WantedBy = ["timers.target"];
      };
    }
    // lib.optionalAttrs hasForge {
      review-requests = {
        Timer = {
          OnCalendar = "*:0/5";
          Persistent = true;
        };
        Install.WantedBy = ["timers.target"];
      };
    };
}
