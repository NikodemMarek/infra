{config, ...}: {
  boot.initrd.systemd = {
    contents."/etc/zfs/rpool.cred".source = ./rpool.cred;
    services.zfs-unlock-rpool-tpm2 = {
      description = "Unlock rpool with the TPM2-sealed passphrase";
      unitConfig.DefaultDependencies = false;
      wantedBy = ["zfs-import-rpool.service"];
      before = ["zfs-import-rpool.service"];
      wants = [config.persist.deviceService "tpm2.target" "systemd-modules-load.service"];
      after = [config.persist.deviceService "tpm2.target" "systemd-modules-load.service"];
      serviceConfig = {
        Type = "oneshot";
        RemainAfterExit = true;
        TimeoutStartSec = "30s";
      };
      script = ''
        zpool import -d ${config.boot.zfs.devNodes} -N rpool || exit 0
        systemd-creds decrypt --name=rpool /etc/zfs/rpool.cred - | zfs load-key rpool \
          || echo "TPM2 unlock of rpool failed, falling back to passphrase prompt"
      '';
    };
  };
}
