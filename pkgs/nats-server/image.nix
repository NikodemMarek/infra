{
  lib,
  dockerTools,
  runCommand,
  nats-server,
}: let
  conf = runCommand "nats.conf" {} ''
    cat ${./nats.conf} ${./leafnode.conf} > $out
    ${lib.getExe nats-server} -c $out -t
  '';
in
  dockerTools.streamLayeredImage {
    name = "nats-server";
    config.Entrypoint = [(lib.getExe nats-server) "-c" "${conf}" "-sd" "/data"];
  }
