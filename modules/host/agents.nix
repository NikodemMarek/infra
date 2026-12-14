{
  pkgs,
  lib,
  config,
  ...
}: let
  cfg = config.services.agents;

  shpoolConfig = pkgs.writeText "shpool.toml" ''
    prompt_prefix = ""
  '';

  imageRef = image: "${image.imageName}:${image.imageTag}";

  jwReapPath = lib.makeBinPath [
    cfg.jwPackage
    cfg.ghPackage
    cfg.glabPackage
    pkgs.jujutsu
    pkgs.git
    pkgs.openssh
  ];

  reviewRequestsPath = lib.makeBinPath [
    cfg.ghPackage
    cfg.glabPackage
  ];
in {
  options.services.agents = {
    enable = lib.mkEnableOption "the local NATS server, the event handlers and the idle Claude session reaper";
    jwPackage = lib.mkPackageOption pkgs "jw" {};
    ghPackage = lib.mkPackageOption pkgs "gh" {};
    glabPackage = lib.mkPackageOption pkgs "glab" {};
    reviewHosts = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [];
      description = "Forge hosts polled for merge/pull requests waiting for the user's review";
    };
    user = lib.mkOption {
      type = lib.types.str;
      description = "User whose rootless podman runs the nats-server and plan-review containers";
    };
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [pkgs.shpool pkgs.natscli pkgs.plan-review];

    virtualisation.oci-containers = {
      backend = "podman";
      containers = {
        nats = {
          imageStream = pkgs.nats-server-image;
          image = imageRef pkgs.nats-server-image;
          cmd = ["--name" config.networking.hostName];
          volumes = ["nats:/data"];
          networks = ["host"];
          podman.user = cfg.user;
        };
        plan-review = {
          imageStream = pkgs.plan-review-image;
          image = imageRef pkgs.plan-review-image;
          volumes = ["plan-review:/state"];
          networks = ["host"];
          podman.user = cfg.user;
        };
      };
    };

    systemd = {
      packages = [pkgs.event-handlers];

      user = {
        sockets.shpool = {
          description = "Shpool session daemon socket";
          wantedBy = ["sockets.target"];
          listenStreams = ["%t/shpool/shpool.socket"];
          socketConfig.SocketMode = "0600";
        };

        services = {
          shpool = {
            description = "Shpool session daemon";
            requires = ["shpool.socket"];
            serviceConfig = {
              ExecStart = "${pkgs.shpool}/bin/shpool --config-file ${shpoolConfig} daemon";
              KillMode = "mixed";
              TimeoutStopSec = "2s";
              SendSIGHUP = true;
            };
          };

          event-handlers = {
            wantedBy = ["default.target"];
            environment = {
              PATH = lib.mkForce "/run/wrappers/bin:/etc/profiles/per-user/%u/bin:/run/current-system/sw/bin";
              SSH_AUTH_SOCK = "%t/ssh-agent";
            };
          };

          jw-reap = {
            description = "Publish MR activity of agent sessions, stop finished or long-idle ones and remove the workspaces whose work is safe";
            environment = {
              PATH = lib.mkForce "${jwReapPath}:/run/wrappers/bin:/etc/profiles/per-user/%u/bin:/run/current-system/sw/bin";
              SSH_AUTH_SOCK = "%t/ssh-agent";
            };
            serviceConfig = {
              Type = "oneshot";
              ExecStart = [
                "-${cfg.jwPackage}/bin/jw poll"
                "${cfg.jwPackage}/bin/jw reap"
              ];
              TimeoutStartSec = "20min";
            };
            startAt = "*:0/3";
          };

          review-requests = lib.mkIf (cfg.reviewHosts != []) {
            description = "Publish a review_requested event for merge/pull requests newly waiting for the user's review";
            environment.PATH = lib.mkForce "${reviewRequestsPath}:/run/wrappers/bin:/etc/profiles/per-user/%u/bin:/run/current-system/sw/bin";
            serviceConfig = {
              Type = "oneshot";
              ExecStart = "${pkgs.review-requests}/bin/review-requests ${lib.escapeShellArgs cfg.reviewHosts}";
              StateDirectory = "review-requests";
            };
            startAt = "*:0/5";
          };
        };

        timers = {
          jw-reap.timerConfig.Persistent = true;
          review-requests = lib.mkIf (cfg.reviewHosts != []) {
            timerConfig.Persistent = true;
          };
        };
      };
    };
  };
}
