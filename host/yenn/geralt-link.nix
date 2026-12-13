{config, ...}: {
  networking.firewall.interfaces.geralt.allowedUDPPorts = [config.services.tailscale.port];
  systemd.network = {
    links."05-geralt" = {
      matchConfig = {
        Driver = "r8152";
        Property = ["ID_VENDOR_ID=0bda" "ID_MODEL_ID=8153"];
      };
      linkConfig.Name = "geralt";
    };
    networks."05-geralt" = {
      matchConfig.Name = "geralt";
      address = ["192.168.200.2/30"];
      linkConfig.RequiredForOnline = "no";
    };
  };
}
