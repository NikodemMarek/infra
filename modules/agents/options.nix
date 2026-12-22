{
  pkgs,
  lib,
  config,
  ...
}: {
  options.services.agents = {
    enable = lib.mkEnableOption "the local NATS server, the event handlers and the idle Claude session reaper";
    jwPackage = lib.mkPackageOption pkgs "jw" {};
    ghPackage = lib.mkPackageOption pkgs "gh" {};
    glabPackage = lib.mkPackageOption pkgs "glab" {};
    reviewRequestsPackage = lib.mkPackageOption pkgs "review-requests" {};
    forgeHosts = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [];
      description = "Forge hosts polled for the user's merge/pull requests and the ones waiting for the user's review";
    };
    reviewRequestsArgs = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = config.services.agents.forgeHosts;
      defaultText = lib.literalExpression "config.services.agents.forgeHosts";
      description = "Arguments of review-requests";
    };
    githubReadTokenFile = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "File holding the read-only GitHub token the forge units (jw-reap, review-requests, dashboard-feed) use as GH_TOKEN";
    };
    ntfyUrl = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Base URL of the ntfy server the event handlers push phone notifications to; null disables them";
    };
    ntfyTokenFile = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "File holding the ntfy access token used to publish to ntfyUrl";
    };
    sshAuthSock = lib.mkOption {
      type = lib.types.str;
      default = "%t/ssh-agent";
      description = "SSH_AUTH_SOCK of the units that call forges over SSH";
    };
    natsLeafnode = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Whether the local NATS server connects to the cluster hub as a leaf node";
    };
  };
}
