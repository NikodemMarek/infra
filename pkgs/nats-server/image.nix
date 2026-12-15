{
  lib,
  dockerTools,
  runCommand,
  nats-server,
  withLeafnode ? false,
}: let
  conf = runCommand "nats.conf" {} ''
    cat ${./nats.conf} ${lib.optionalString withLeafnode ./leafnodes.conf} > $out
    ${lib.getExe nats-server} -c $out -t
  '';
in
  dockerTools.streamLayeredImage {
    name = "nats-server";
    config.Entrypoint = [(lib.getExe nats-server) "-c" "${conf}"];
  }
