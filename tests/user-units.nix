{pkgs}: let
  stub = name: script: pkgs.writeShellScriptBin name script;

  idle = name: stub name "exec sleep infinity";

  slowHandler = pkgs.writeShellApplication {
    name = "slow-handler";
    runtimeInputs = [pkgs.jq pkgs.coreutils];
    text = ''
      id=$(jq -r .id)
      echo "start $id" >>/tmp/handled
      while [[ ! -e /tmp/release-handler ]]; do sleep 1; done
      echo "done $id" >>/tmp/handled
    '';
  };

  testPkgs = pkgs.extend (_: prev: {
    jw = stub "jw" ''
      [[ $1 == reap ]] || exit 0
      echo $$ >/tmp/reap.pid
      while [[ ! -e /tmp/release-reap ]]; do sleep 1; done
      echo done >>/tmp/reaped
    '';
    dashboard = idle "dashboard" // {serverUrl = "http://127.0.0.1:4388";};
    dashboard-feed = idle "dashboard-feed";
    limit-resume = stub "limit-resume" "exit 0";
    event-handlers = prev.event-handlers.override {
      handlers = pkgs.writeText "handlers" ''
        events.test.slow ${pkgs.lib.getExe slowHandler}
      '';
    };
  });

  packagedUnits = generation:
    pkgs.linkFarm "packaged-units-${generation}" (map (name: {
      name = "lib/systemd/user/${name}";
      path = pkgs.writeText name ''
        [Service]
        Environment=GENERATION=${generation}
        ExecStart=${pkgs.coreutils}/bin/sleep infinity
      '';
    }) ["xdg-permission-store.service" "wireplumber@.service"]);

  agentServices = [
    "shpool"
    "event-handlers"
    "dashboard-follow"
    "dashboard-feed"
    "jw-reap"
    "limit-resume"
    "review-requests"
  ];
in
  testPkgs.testers.runNixOSTest {
    name = "user-units-switch";

    nodes.machine = {
      lib,
      config,
      ...
    }: let
      inherit (config.test) generation;
      isNext = generation == "next";
      sleeper = {
        wantedBy = ["default.target"];
        serviceConfig.ExecStart = "${pkgs.coreutils}/bin/sleep infinity";
      };
    in {
      imports = [
        ../modules/host/agents.nix
        ../host/yenn/kept-user-units.nix
      ];

      options.test.generation = lib.mkOption {
        type = lib.types.str;
        default = "base";
      };

      config = {
        users.users = {
          alice = {
            isNormalUser = true;
            uid = 1000;
            linger = true;
          };
          bob = {
            isNormalUser = true;
            uid = 1001;
          };
        };

        services = {
          agents = {
            enable = true;
            user = "alice";
            ghPackage = stub "gh" "exit 0";
            glabPackage = stub "glab" "exit 0";
            reviewRequestsPackage = stub "review-requests" "exit 0";
            forgeHosts = ["example.com"];
          };
          nats = {
            enable = true;
            jetstream = true;
            settings.host = "127.0.0.1";
          };
        };

        virtualisation.oci-containers.containers = lib.mkForce {};

        environment.systemPackages = [testPkgs.event-bus];

        systemd = {
          packages = [(packagedUnits generation)];
          user = {
            services = lib.mkMerge [
              (lib.genAttrs agentServices (_: {environment.GENERATION = generation;}))
              (lib.mkIf (!isNext) {old-wanted = sleeper;})
              (lib.mkIf isNext {
                new-wanted = sleeper;
                broken = {
                  wantedBy = ["default.target"];
                  serviceConfig = {
                    Type = "simple";
                    ExecStart = "${pkgs.coreutils}/bin/false";
                  };
                };
              })
            ];
            sockets.shpool.socketConfig = lib.mkIf isNext {Backlog = 64;};
            timers.limit-resume.timerConfig.OnCalendar = lib.mkIf isNext (lib.mkForce "*:0/30");
          };
        };

        specialisation.next.configuration.test.generation = "next";
      };
    };

    testScript = ''
      def user(command):
          return f"runuser -u alice -- env XDG_RUNTIME_DIR=/run/user/1000 {command}"

      def show(unit, prop):
          return machine.succeed(user(f"systemctl --user show -p {prop} --value '{unit}'")).strip()

      def main_pid(unit):
          pid = show(unit, "MainPID")
          assert pid != "0", f"{unit} is not running"
          return pid

      def pids(pattern):
          return set(machine.succeed(f"pgrep -f '{pattern}'").split())

      def publish(event_id):
          machine.succeed(f"""echo '{{"id":"{event_id}"}}' | event-pub test.slow""")

      def handled():
          return machine.succeed("cat /tmp/handled").splitlines()

      machine.wait_for_unit("nats.service")
      machine.wait_for_unit("user@1000.service")
      for unit in ["shpool.socket", "event-handlers.service", "dashboard-follow.service", "dashboard-feed.service", "old-wanted.service", "limit-resume.timer"]:
          machine.wait_until_succeeds(user(f"systemctl --user is-active {unit}"))

      machine.succeed(user("systemd-run --user --unit=attach --setenv=TERM=xterm script -qfec \"shpool attach -c '${pkgs.coreutils}/bin/sleep 4242' work\" /dev/null"))
      machine.wait_until_succeeds("pgrep -f 'sleep 4242$'")
      machine.succeed(user("systemd-run --user --unit=transient sleep 4343"))
      machine.succeed(user("systemctl --user start xdg-permission-store.service wireplumber@x.service"))
      machine.succeed(user("systemctl --user start --no-block jw-reap.service"))
      machine.wait_until_succeeds("test -s /tmp/reap.pid")

      machine.wait_until_succeeds("${pkgs.natscli}/bin/nats consumer info EVENTS slow-handler")
      publish("in-flight")
      machine.wait_until_succeeds("grep -qx 'start in-flight' /tmp/handled")

      kept = ["shpool.service", "xdg-permission-store.service", "wireplumber@x.service", "transient.service"]
      restarted = ["event-handlers.service", "dashboard-follow.service", "dashboard-feed.service"]
      before = {unit: main_pid(unit) for unit in kept + restarted}
      session = pids("sleep 4242$")
      reap = machine.succeed("cat /tmp/reap.pid").strip()
      socket_since = show("shpool.socket", "ActiveEnterTimestampMonotonic")
      subscribers = pids("[e]vent-subscribe|[c]onsumer next")

      base = machine.succeed("readlink -f /run/current-system").strip()
      print(machine.succeed(f"{base}/specialisation/next/bin/switch-to-configuration test 2>&1"))

      for unit in kept:
          assert main_pid(unit) == before[unit], f"{unit} was restarted"
      for unit in restarted:
          machine.wait_until_succeeds(user(f"systemctl --user is-active {unit}"))
          assert main_pid(unit) != before[unit], f"{unit} was not restarted"
          assert "GENERATION=next" in show(unit, "Environment")
      for unit in ["shpool.service", "xdg-permission-store.service", "wireplumber@x.service"]:
          assert "GENERATION=next" in show(unit, "Environment"), f"{unit} definition did not change"

      assert pids("sleep 4242$") == session
      assert show("shpool.socket", "ActiveEnterTimestampMonotonic") == socket_since
      assert "work" in machine.succeed(user("shpool list"))

      machine.wait_until_succeeds(user("systemctl --user is-active new-wanted.service"))
      machine.fail(user("systemctl --user is-active old-wanted.service"))
      machine.wait_until_succeeds(user("systemctl --user is-failed broken.service"))
      machine.succeed(user("systemctl --user is-active limit-resume.timer"))
      assert "00/30" in show("limit-resume.timer", "TimersCalendar")

      machine.succeed(f"kill -0 {reap}")
      assert show("jw-reap.service", "ActiveState") == "activating"
      machine.succeed("touch /tmp/release-reap")
      machine.wait_until_succeeds("grep -qx done /tmp/reaped")

      machine.wait_until_succeeds(user("systemctl --user is-active event-handlers.service"))
      publish("after")
      machine.succeed("touch /tmp/release-handler")
      machine.wait_until_succeeds("grep -qx 'done in-flight' /tmp/handled")
      machine.wait_until_succeeds("grep -qx 'done after' /tmp/handled")
      for pid in subscribers:
          machine.wait_until_fails(f"kill -0 {pid}", timeout=60)
      machine.sleep(5)
      assert sorted(handled()) == ["done after", "done in-flight", "start after", "start in-flight"], handled()
      assert show("event-handlers.service", "NRestarts") == "0", "event-handlers is crash-looping"

      machine.fail("test -e /run/user/1001")
      machine.fail("systemctl is-active user@1001.service")
      machine.succeed(f"{base}/bin/switch-to-configuration test")
      machine.fail("systemctl is-active user@1001.service")
    '';
  }
