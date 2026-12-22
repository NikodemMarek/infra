{
  lib,
  config,
  inputs,
  ...
}: {
  sops = {
    defaultSopsFile = "${inputs.secrets}/${config.networking.hostName}.yaml";
    defaultSopsFormat = "yaml";

    age = {
      sshKeyPaths = ["/persist/data/etc/ssh/ssh_host_ed25519_key"];
    };

    secrets =
      lib.mapAttrs (_: s:
        {
          inherit (s) owner group mode neededForUsers restartUnits;
        }
        // lib.optionalAttrs (!s.neededForUsers) {
          inherit (s) path;
        })
      config.secrets;
  };
}
