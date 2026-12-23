{pkgs}: let
  stubClaude = let
    stub =
      pkgs.writeShellApplication {
        name = "claude";
        runtimeInputs = [pkgs.coreutils pkgs.gnused];
        text = ''
          prompt=$(tr '\n' ' ')
          case " $* " in
            *" --agent "*)
              echo "$prompt" > worker.txt
              [[ "$prompt" != *"stay busy"* ]] || sleep infinity
              ;;
            *)
              while [ ! -e release ]; do sleep 1; done
              case "$prompt" in
                *coordinate*)
                  started=$(jw agent --agent coder -r @ -- relayed 2>&1)
                  worker=$(printf '%s\n' "$started" | sed -n 's/^jw: started \([^ ]*\) in .*/\1/p')
                  while :; do
                    results=$(jw session results -s "$worker")
                    case "$results" in
                      *"token present: relayed"*) break ;;
                    esac
                    sleep 1
                  done
                  jw session take "$worker" > /dev/null
                  ;;
              esac
              ;;
          esac
          secret=missing
          [ -n "''${CLAUDE_CODE_OAUTH_TOKEN:-}" ] && secret=present
          printf '{"type":"result","session_id":"stub","is_error":false,"result":"token %s: %s"}\n' "$secret" "$prompt"
        '';
      }
      // {
        knowledgeFile = "/nonexistent";
        override = _: stub;
      };
  in
    stub;

  sandbox = pkgs.agent-sandbox.override {
    claude = stubClaude;
    secrets.CLAUDE_CODE_OAUTH_TOKEN = "/etc/agent-token";
  };

  jw = pkgs.jw.override {
    sessionsRoot = "/home/alice/sessions";
    inherit sandbox;
  };
in
  pkgs.testers.runNixOSTest {
    name = "agent-sandbox";

    nodes.machine = {
      virtualisation = {
        memorySize = 4096;
        diskSize = 10240;
        cores = 2;
        podman.enable = true;
      };

      services.nats = {
        enable = true;
        jetstream = true;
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

      systemd.user.settings.Manager.DefaultEnvironment = "PATH=/run/wrappers/bin:/run/current-system/sw/bin";
      systemd.tmpfiles.rules = ["d /nix/var/nix/daemon-socket 0755 root root -"];

      environment.etc."agent-token".text = "test-token";
      environment.systemPackages = [sandbox jw pkgs.jujutsu pkgs.git];
    };

    testScript = ''
      import re
      import shlex

      PREFIX = "export XDG_RUNTIME_DIR=/run/user/1000 AGENT_SESSION=sup JJ_USER=alice JJ_EMAIL=alice@example.com; "

      def wrap(cmd):
          return "runuser -l alice -c " + shlex.quote(PREFIX + cmd)

      def alice(cmd):
          return machine.succeed(wrap(cmd))

      def alice_status(cmd):
          return machine.execute(wrap(cmd))[0]

      def started(cmd):
          out = alice(cmd + " 2>&1")
          return re.findall(r"started (\S+) in", out)[0]

      machine.wait_for_unit("nats.service")
      machine.wait_for_open_port(4222)
      machine.wait_for_unit("user@1000.service")

      alice("mkdir -p ~/ro ~/rw && touch ~/ro/marker && ln -s ~/ro ~/link && jj git init --no-colocate ~/rw")
      assert "marker" in alice("agent-sandbox --offline --read $HOME/ro -- ls $HOME/ro")
      assert alice_status("agent-sandbox --offline --read ro -- true") == 2
      assert alice_status("agent-sandbox --offline --read $HOME/link -- true") == 2
      commit = alice("agent-sandbox --offline --write $HOME/rw -- jj -R $HOME/rw log --no-graph -r @ -T commit_id").strip()
      assert re.fullmatch("[0-9a-f]{40,64}", commit), commit

      alice("mkdir -p ~/sessions && jj git init --no-colocate ~/sessions/sup")
      alice("cd ~/sessions/sup && jj git remote add origin https://example.com/test/repo && echo base > base.txt && jj describe -m base && jj new")
      alice("jw session set -s sup --workspace $HOME/sessions/sup")

      worker = started("cd ~/sessions/sup && jw agent --agent coder -r @ -- implement it")
      machine.wait_until_succeeds(wrap(f"jw session results -s {worker} | grep -q 'token present: implement it'"))
      alice(f"cd ~/sessions/sup && jw session take {worker}")
      alice("cd ~/sessions/sup && jj file list -r @ | grep -x worker.txt")

      coordinator = started("cd ~/sessions/sup && jw agent --sandbox --reports-to sup -r @ -- coordinate")
      machine.wait_until_succeeds(wrap(f"podman ps --format '{{{{.Names}}}}' | grep -x agent-{coordinator}"))
      alice(f"touch ~/sessions/{coordinator}/release")
      machine.wait_until_succeeds(wrap(f"jw session results -s {coordinator} | grep -q 'token present: coordinate'"))
      machine.wait_until_fails(wrap(f"podman ps --format '{{{{.Names}}}}' | grep -x agent-{coordinator}"))
      alice(f"cd ~/sessions/{coordinator} && jj file show -r @ worker.txt | grep -q relayed")

      alice(f"jw msg {coordinator} -- again")
      machine.wait_until_succeeds(wrap(f"jw session results -s {coordinator} | grep -q 'token present: .*again'"), timeout=120)

      killed = started("cd ~/sessions/sup && jw agent --agent coder -r @ -- stay busy")
      machine.wait_until_succeeds(wrap(f"grep -q 'stay busy' ~/sessions/{killed}/worker.txt"))
      alice(f"systemctl --user is-active jw-worker-{killed}")
      assert f"died {killed}" not in alice("jw poll")
      alice(f"systemctl --user kill --signal=SIGKILL jw-worker-{killed}")
      machine.wait_until_fails(wrap(f"systemctl --user is-active jw-worker-{killed}"))
      assert f"died {killed}" in alice("jw poll")
      assert '"kind":"died"' in alice(f"jw session results -s {killed}")
    '';
  }
