{
  lib,
  runCommand,
  writeText,
  writeShellApplication,
  jq,
  nftables,
  util-linux,
}: let
  ranges = {
    ip4 = [
      "0.0.0.0/8"
      "10.0.0.0/8"
      "100.64.0.0/10"
      "127.0.0.0/8"
      "169.254.0.0/16"
      "172.16.0.0/12"
      "192.168.0.0/16"
      "224.0.0.0/3"
    ];
    ip6 = [
      "::ffff:0:0/96"
      "fc00::/7"
      "fe80::/10"
      "ff00::/8"
    ];
  };

  set = lib.concatStringsSep ", ";

  rules = writeText "agent-egress.nft" ''
    table inet agent-egress {
      chain output {
        type filter hook output priority 0;
        oifname "lo" accept
        ip daddr 169.254.1.1 meta l4proto { tcp, udp } th dport 53 accept
        ip daddr { ${set ranges.ip4} } reject
        ip6 daddr { ${set ranges.ip6} } reject
      }
    }
  '';

  apply = writeShellApplication {
    name = "agent-egress-apply";
    runtimeInputs = [jq util-linux nftables];
    text = ''
      pid=$(jq -er .pid)
      nsenter --target "$pid" --net -- nft -f ${rules}
    '';
  };

  hook = writeText "egress.json" (builtins.toJSON {
    version = "1.0.0";
    hook.path = lib.getExe apply;
    when.always = true;
    stages = ["createRuntime"];
  });
in
  runCommand "agent-egress-hook" {passthru = {inherit ranges;};} ''
    install -D ${hook} $out/hooks.d/egress.json
  ''
