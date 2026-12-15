# uses pkgs.<name> so the consumer's overlays apply
{
  config,
  lib,
  pkgs,
  ...
}: let
  cfg = config.services.agents;

  jw = pkgs.jw.override {projectsRoot = cfg.projectsDir;};

  # without this shpool types a prompt-setup command into the session's stdin,
  # which for Claude sessions is Claude's input
  shpoolConfig = pkgs.writeText "shpool.toml" ''
    prompt_prefix = ""
  '';

  pathTail = "${config.home.profileDirectory}/bin:/run/wrappers/bin:/run/current-system/sw/bin:/usr/bin:/bin";

  hasForgeHosts = cfg.forgeHosts != [];
in {
  options.services.agents = {
    projectsDir = lib.mkOption {
      type = lib.types.strMatching "/.*";
      description = "Absolute directory holding the repositories agents work in";
    };
    tmFile = lib.mkOption {
      type = lib.types.str;
      description = "Task list file of the agents' tm";
    };
    claudePackage = lib.mkPackageOption pkgs "claude" {};
    reviewRequestsPackage = lib.mkPackageOption pkgs "review-requests" {};
    sshAuthSock = lib.mkOption {
      type = lib.types.str;
      default = "%t/ssh-agent";
      description = "SSH agent socket the agent units use";
    };
    forgeHosts = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [];
      description = "Forge hosts polled for the user's merge/pull requests and the ones waiting for the user's review";
    };
    reviewExclude = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [];
      description = "Projects whose review requests are not published";
    };
  };

  config = {
    home.packages = [
      (cfg.claudePackage.extend {
        inherit (cfg) projectsDir;
        settings.env.TM_FILE = cfg.tmFile;
      })
      jw
      pkgs.jj-upload
      pkgs.jujutsu
      pkgs.tm
      pkgs.agent-task
      pkgs.event-bus
      pkgs.natscli
      pkgs.shpool
      pkgs.plan-review
    ];

    home.activation.agentsLinger = lib.hm.dag.entryAfter ["writeBoundary"] ''
      if [ ! -e /var/lib/systemd/linger/${config.home.username} ]; then
        echo "agents: lingering is off, run: sudo loginctl enable-linger ${config.home.username}" >&2
      fi
    '';

    systemd.user = {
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

      services = {
        shpool = {
          Unit = {
            Description = "Shpool session daemon";
            Requires = ["shpool.socket"];
            # restarting it kills every pooled session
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
            ExecStart = lib.getExe pkgs.event-handlers;
            Environment = [
              "SSH_AUTH_SOCK=${cfg.sshAuthSock}"
              "TM_FILE=${cfg.tmFile}"
            ];
            Restart = "always";
            RestartSec = 2;
            KillMode = "process";
          };
          Install.WantedBy = ["default.target"];
        };

        jw-reap = {
          Unit.Description = "Publish MR activity of agent sessions, stop finished or long-idle ones and remove the workspaces whose work is safe";
          Service = {
            Type = "oneshot";
            ExecStart = [
              "-${jw}/bin/jw poll"
              "${jw}/bin/jw reap"
            ];
            TimeoutStartSec = "20min";
            Environment = [
              "PATH=${lib.makeBinPath [jw pkgs.jujutsu pkgs.git pkgs.openssh]}:${pathTail}"
              "SSH_AUTH_SOCK=${cfg.sshAuthSock}"
            ];
          };
        };

        review-requests = lib.mkIf hasForgeHosts {
          Unit.Description = "Publish a review_requested event for merge/pull requests newly waiting for the user's review";
          Service = {
            Type = "oneshot";
            ExecStart = "${cfg.reviewRequestsPackage}/bin/review-requests ${lib.escapeShellArgs (lib.concatMap (project: ["--exclude" project]) cfg.reviewExclude ++ cfg.forgeHosts)}";
            StateDirectory = "review-requests";
            Environment = ["PATH=${pathTail}"];
          };
        };

        dashboard-feed = lib.mkIf hasForgeHosts {
          Unit.Description = "Post snapshots of sessions, merge requests, to-dos and usage to the plan-review dashboard";
          Service = {
            ExecStart = "${pkgs.dashboard-feed}/bin/dashboard-feed ${lib.escapeShellArgs (lib.concatMap (host: ["--host" host]) cfg.forgeHosts)}";
            Environment = [
              "PATH=${lib.makeBinPath [jw]}:${pathTail}"
              "TM_FILE=${cfg.tmFile}"
            ];
            Restart = "always";
            RestartSec = 5;
          };
          Install.WantedBy = ["default.target"];
        };
      };

      timers = {
        jw-reap = {
          Timer = {
            OnCalendar = "*:0/3";
            Persistent = true;
          };
          Install.WantedBy = ["timers.target"];
        };
        review-requests = lib.mkIf hasForgeHosts {
          Timer = {
            OnCalendar = "*:0/5";
            Persistent = true;
          };
          Install.WantedBy = ["timers.target"];
        };
      };
    };
  };
}
