{device, ...}: {
  disko.devices = {
    disk.single = {
      inherit device;
      type = "disk";
      content = {
        type = "gpt";
        partitions = {
          root = {
            size = "100%";
            content = {
              type = "btrfs";
              subvolumes = {
                "/data" = {
                  mountOptions = ["compress=zstd" "nofail" "rw" "users"];
                  mountpoint = "/mnt/data";
                };
              };
            };
          };
        };
      };
    };
  };
}
