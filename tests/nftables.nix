{pkgs}: let
  common = {lib, ...}: {
    imports = [
      ../host/features/global/networking.nix
      ../host/features/optional/libvirt.nix
      ../host/features/optional/tailscale.nix
    ];

    options.persist.generated.directories = lib.mkOption {
      type = lib.types.listOf lib.types.attrs;
      default = [];
    };

    config = {
      virtualisation = {
        memorySize = 2048;
        docker.enable = true;
      };
      boot = {
        kernelParams = lib.mkForce [];
        kernelModules = lib.mkForce [];
        initrd.kernelModules = lib.mkForce [];
      };
      services.resolved.enable = lib.mkForce false;
      systemd.network.enable = lib.mkForce false;
      networking.useNetworkd = lib.mkForce false;
      specialisation.extra-port.configuration.networking.firewall.allowedTCPPorts = [8765];
    };
  };
in
  pkgs.testers.runNixOSTest {
    name = "nftables-reload";

    nodes = {
      plain = {imports = [common];};
      k3sLike = {lib, ...}: {
        imports = [common];
        networking.nftables.flushRuleset = lib.mkForce false;
      };
    };

    testScript = ''
      import json

      own = [("inet", "nixos-fw"), ("inet", "libvirt-filter"), ("ip", "libvirt-nat"), ("inet", "tailscale-filter"), ("ip", "tailscale-nat")]

      def snapshot(m):
          return json.loads(m.succeed("nft -j list ruleset"))["nftables"]

      def tables(items):
          return [(i["table"]["family"], i["table"]["name"]) for i in items if "table" in i]

      def rule_counts(items):
          counts = {}
          for i in items:
              if "rule" in i:
                  key = (i["rule"]["family"], i["rule"]["table"])
                  counts[key] = counts.get(key, 0) + 1
          return counts

      def check(m, step, baseline, foreign, port_expected):
          items = snapshot(m)
          present = tables(items)
          counts = rule_counts(items)
          for key in own:
              n = present.count(key)
              assert n == 1, f"{m.name} {step}: table {key} present {n} times"
              expected = baseline[key] + (1 if port_expected and key == ("inet", "nixos-fw") else 0)
              assert counts.get(key, 0) == expected, f"{m.name} {step}: table {key} has {counts.get(key, 0)} rules, expected {expected}"
          for key in foreign:
              assert key in present, f"{m.name} {step}: foreign table {key} disappeared"
          fw = m.succeed("nft list table inet nixos-fw")
          assert ("8765" in fw) == port_expected, f"{m.name} {step}: nixos-fw port 8765 present={'8765' in fw}, expected={port_expected}"

      for m in machines:
          m.wait_for_unit("nftables.service")
          m.wait_for_unit("docker.service")
          m.succeed("nft add table ip kube-proxy-stub")
          m.succeed("nft add chain ip kube-proxy-stub c")
          items = snapshot(m)
          present = tables(items)
          counts = rule_counts(items)
          baseline = {key: counts.get(key, 0) for key in own}
          foreign = [t for t in present if t not in own]
          assert ("ip", "kube-proxy-stub") in foreign
          assert len(foreign) > 1, f"{m.name} boot: docker created no tables"
          check(m, "boot", baseline, foreign, False)

          m.succeed("systemctl reload nftables.service")
          check(m, "reload", baseline, foreign, False)

          base = m.succeed("readlink -f /run/current-system").strip()
          m.succeed(f"{base}/specialisation/extra-port/bin/switch-to-configuration test")
          check(m, "switch to specialisation", baseline, foreign, True)

          m.succeed(f"{base}/bin/switch-to-configuration test")
          check(m, "switch back", baseline, foreign, False)
    '';
  }
