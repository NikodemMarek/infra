{
  config,
  pkgs,
  ...
}: let
  imageRef = image: "${image.imageName}:${image.imageTag}";
in {
  virtualisation.oci-containers = {
    backend = "podman";
    containers = {
      nats = {
        imageStream = pkgs.nats-server-image;
        image = imageRef pkgs.nats-server-image;
        cmd = ["--name" config.networking.hostName];
        volumes = ["nats:/data"];
        networks = ["host"];
        podman.user = "nikodem";
      };
      plan-review = {
        imageStream = pkgs.plan-review-image;
        image = imageRef pkgs.plan-review-image;
        volumes = ["plan-review:/state"];
        networks = ["host"];
        podman.user = "nikodem";
      };
    };
  };
}
