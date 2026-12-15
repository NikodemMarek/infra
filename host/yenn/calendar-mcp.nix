{config, ...}: {
  secrets.caldav_mcp_env = {
    owner = "nikodem";
    group = "users";
  };

  virtualisation.oci-containers.containers.caldav-mcp = {
    image = "ghcr.io/langmail/caldav-mcp:3.1.0@sha256:a376e82851534a381ce7ab383eaaab5967cf174830375e18d22b528b39b4c782";
    environment = {
      CALDAV_BASE_URL = "https://radicale.nkmrk.com/";
      CALDAV_USERNAME = "agent";
      CALDAV_CALENDAR_HOMES = "/nikodem/";
      MCP_ACCESS = "read-only";
      MCP_HOST = "127.0.0.1";
      MCP_PORT = "4389";
    };
    environmentFiles = [config.secrets.caldav_mcp_env.path];
    networks = ["host"];
    podman.user = "nikodem";
  };

  systemd.services.podman-caldav-mcp = {
    # the server exits at startup while Radicale is unreachable (wg0 down) and never retries
    unitConfig.StartLimitIntervalSec = 0;
    serviceConfig.RestartSec = "30s";
  };
}
