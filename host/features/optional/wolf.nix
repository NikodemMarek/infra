{
  virtualisation.oci-containers = {
    backend = "docker";
    containers.wolf = {
      image = "ghcr.io/games-on-whales/wolf:stable@sha256:b0ef253739f9bd49b71eba7e150c955fd05990c0d409e666d89236995351551a";
      networks = ["host"];
      devices = ["/dev/dri" "/dev/uinput" "/dev/uhid"];
      extraOptions = ["--device-cgroup-rule=c 13:* rmw"];
      environment.WOLF_SKIP_WAYLAND_SOCKET_WAIT = "TRUE";
      volumes = [
        "/etc/wolf:/etc/wolf:rw"
        "/var/run/docker.sock:/var/run/docker.sock:rw"
        "/dev:/dev:rw"
        "/run/udev:/run/udev:rw"
      ];
    };
  };

  systemd.services.docker-wolf.unitConfig.RequiresMountsFor = "/etc/wolf";

  boot.kernelModules = ["uinput" "uhid"];

  services.udev.extraRules = ''
    KERNEL=="uinput", SUBSYSTEM=="misc", MODE="0660", GROUP="input", OPTIONS+="static_node=uinput", TAG+="uaccess"
    KERNEL=="uhid", MODE="0660", GROUP="input", TAG+="uaccess"
    SUBSYSTEM=="input",  ATTR{name}=="Wolf *virtual*",  MODE="0660", GROUP="input", ENV{ID_SEAT}="seat9", TAG-="uaccess"
    SUBSYSTEMS=="input", ATTRS{name}=="Wolf *virtual*", MODE="0660", GROUP="input", ENV{ID_SEAT}="seat9", TAG-="uaccess"
    KERNEL=="hidraw*",   ATTRS{uevent}=="*HID_NAME=Wolf *virtual*", MODE="0660", GROUP="input", ENV{ID_SEAT}="seat9", TAG-="uaccess"
  '';

  persist.data.directories = ["/etc/wolf"];
}
