{pkgs}: let
  stubClaude = let
    stub =
      pkgs.writeShellScriptBin "claude" ""
      // {
        knowledgeFile = "/nonexistent";
        override = _: stub;
      };
  in
    stub;

  sandbox = pkgs.agent-sandbox.override {
    claude = stubClaude;
    coordinatorSecrets.GH_TOKEN = "/etc/coordinator-token";
  };

  storeLine = pkgs.writeShellScript "store-line" ''
    ${pkgs.coreutils}/bin/head -n1 > "$HOME/typed"
    exec ${pkgs.coreutils}/bin/sleep infinity
  '';

  terminal = pkgs.writeShellScript "terminal" ''
    exec ${pkgs.foot}/bin/foot ${storeLine}
  '';

  useDesktop = pkgs.writeShellApplication {
    name = "use-desktop";
    runtimeInputs = [pkgs.coreutils pkgs.findutils pkgs.jq];
    text = ''
      sockets=$(find /run /tmp /home -exec test -S {} \; -print | sort)
      [ "$sockets" = $'/run/agent/relay.sock\n/run/agent/wayland.sock' ]
      [ "$WAYLAND_DISPLAY" = /run/agent/wayland.sock ]
      [ "$AGENT_DESKTOP_HOST_NOTIFY" = 0 ]
      [ -z "''${HYPRLAND_INSTANCE_SIGNATURE:-}''${DBUS_SESSION_BUS_ADDRESS:-}''${GH_TOKEN:-}" ]
      [ ! -e /home/alice/marker ]
      [ ! -e /run/user/1000 ]

      started=$(agent-desktop host start)
      echo "$started"
      session=$(jq -er .session <<< "$started")
      AGENT_DESKTOP_HOST_KEY=$(jq -er .host_key <<< "$started")
      export AGENT_DESKTOP_HOST_KEY

      agent-desktop wait "$session" --app-id foot

      shot=$(agent-desktop screenshot "$session" --scale 0.5)
      echo "$shot"
      jq -e '.scale == 0.5' <<< "$shot"
      path=$(jq -er .path <<< "$shot")
      [ -s "$path" ]
      [ "$(head -c 4 "$path" | tail -c 3)" = PNG ]

      agent-desktop type "$session" 'zażółć gęślą jaźń'
      agent-desktop key "$session" Return
      agent-desktop host stop
    '';
  };

  expectNoDesktop = pkgs.writeShellScript "expect-no-desktop" ''
    [ ! -e /run/agent/wayland.sock ] || exit 1
    [ -z "''${WAYLAND_DISPLAY:-}''${HYPRLAND_INSTANCE_SIGNATURE:-}" ] || exit 1
    ! command -v agent-desktop
  '';
in
  pkgs.testers.runNixOSTest {
    name = "agent-sandbox-desktop";

    nodes.machine = {
      virtualisation = {
        memorySize = 2048;
        diskSize = 8192;
        cores = 2;
        podman.enable = true;
      };

      users.users.alice = {
        isNormalUser = true;
        uid = 1000;
        linger = true;
      };

      networking.defaultGateway = {
        address = "192.168.1.254";
        interface = "eth1";
      };

      fonts.packages = [pkgs.dejavu_fonts];

      systemd.user.services.desktop = {
        environment = {
          LANG = "C.UTF-8";
          WLR_BACKENDS = "headless";
          WLR_RENDERER = "pixman";
          WLR_LIBINPUT_NO_DEVICES = "1";
        };
        serviceConfig.ExecStart = "${pkgs.labwc}/bin/labwc -C ${pkgs.emptyDirectory} -s ${terminal}";
      };

      systemd.tmpfiles.rules = ["d /nix/var/nix/daemon-socket 0755 root root -"];

      environment.etc."coordinator-token".text = "coordinator-token";
      environment.systemPackages = [sandbox];
    };

    testScript = ''
      import shlex

      PREFIX = "export XDG_RUNTIME_DIR=/run/user/1000; cd ~/ws 2>/dev/null; "
      SANDBOXED = (
          "systemd-run --user --collect --property=Delegate=yes "
          "--working-directory=/home/alice/ws --setenv=HYPRLAND_INSTANCE_SIGNATURE=host "
      )
      RELATIVE = "--setenv=WAYLAND_DISPLAY=wayland-0 "
      ABSOLUTE = "--setenv=WAYLAND_DISPLAY=/run/user/1000/wayland-0 "

      def wrap(cmd):
          return "runuser -l alice -c " + shlex.quote(PREFIX + cmd)

      def alice(cmd):
          return machine.succeed(wrap(cmd))

      def alice_status(cmd):
          return machine.execute(wrap(cmd))[0]

      def launch(session, options, command):
          return f"agent-sandbox --session {session} --dir /home/alice/s {options} -- {command}"

      machine.wait_for_unit("user@1000.service")
      alice("mkdir ~/ws && touch ~/marker")
      alice("systemctl --user start desktop")
      machine.wait_until_succeeds("test -S /run/user/1000/wayland-0")
      machine.wait_until_succeeds("pgrep -u alice -x foot")

      refused = launch("refused", "--desktop", "true")
      assert alice_status(f"env -u WAYLAND_DISPLAY {refused}") == 2
      assert alice_status(f"WAYLAND_DISPLAY=absent {refused}") == 2
      assert alice_status(f"WAYLAND_DISPLAY=/home/alice/marker {refused}") == 2
      assert alice_status("WAYLAND_DISPLAY=wayland-0 " + launch("refused", "--desktop --coordinator", "true")) == 2
      assert alice("podman images --quiet") == ""
      assert alice("podman ps --all --quiet") == ""

      alice(SANDBOXED + RELATIVE + "--wait --pipe " + launch("plain", "", "${expectNoDesktop}") + " 2>&1")

      print(alice(SANDBOXED + RELATIVE + "--wait --pipe " + launch("used","--desktop", "${pkgs.lib.getExe useDesktop}") + " 2>&1"))
      machine.wait_until_succeeds("test -s /home/alice/typed")
      typed = machine.succeed("cat /home/alice/typed")
      assert typed == "zażółć gęślą jaźń\n", repr(typed)

      hold = "sh -c 'agent-desktop host start > started && exec sleep infinity'"
      alice(SANDBOXED + ABSOLUTE + "--unit=held " + launch("held", "--desktop", hold))
      machine.wait_until_succeeds("grep -q host_key /home/alice/ws/started")
      alice("podman kill agent-held")
      machine.wait_until_fails(wrap("systemctl --user is-active held"))
      alice("systemctl --user is-active desktop")
      machine.succeed("pgrep -u alice -x labwc")
      machine.succeed("pgrep -u alice -x foot")
    '';
  }
