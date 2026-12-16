{
  dockerTools,
  buildEnv,
  symlinkJoin,
  writeTextDir,
  writeShellApplication,
  agent-relay,
  bashInteractive,
  cacert,
  claude,
  claude-hooks,
  coreutils,
  gh,
  git,
  jujutsu,
  jw,
  nix,
}: let
  relayShim = name: text:
    writeShellApplication {
      inherit name text;
      runtimeInputs = [agent-relay];
    };

  relayShims = symlinkJoin {
    name = "agent-relay-shims";
    paths = [
      (relayShim "jw" ''
        case "''${1:-}" in
          hook | info) NATS_URL=nats://127.0.0.1:1 exec ${jw}/bin/jw "$@" ;;
          *) exec agent-relay send jw "$@" ;;
        esac
      '')
      (relayShim "plan-review" ''
        if [ "''${1:-}" = publish ] && [ "$#" -eq 3 ] && [ "$2" != - ]; then
          exec agent-relay send plan-review publish - "$3" < "$2"
        fi
        exec agent-relay send plan-review "$@"
      '')
      (relayShim "event-pub" ''
        exec agent-relay send event-pub "$@"
      '')
    ];
  };

  sandboxedClaude = claude.override {
    claude-hooks = claude-hooks.override {
      jw = relayShims;
      event-bus = relayShims;
    };
  };

  tools = buildEnv {
    name = "agent-base-env";
    paths = [
      agent-relay
      bashInteractive
      cacert
      sandboxedClaude
      coreutils
      gh
      git
      jujutsu
      nix
      relayShims
    ];
    pathsToLink = ["/bin" "/etc/ssl"];
  };

  nixConf = writeTextDir "etc/nix/nix.conf" ''
    experimental-features = nix-command flakes
  '';

  gitConfig = writeTextDir "etc/gitconfig" ''
    [credential "https://github.com"]
        helper =
        helper = !gh auth git-credential
    [url "https://github.com/"]
        insteadOf = git@github.com:
        insteadOf = ssh://git@github.com/
  '';
in
  dockerTools.streamLayeredImage {
    name = "agent-base";
    includeStorePaths = false;
    contents = [tools nixConf gitConfig];
    extraCommands = ''
      mkdir -p etc usr/bin
      cp ${dockerTools.fakeNss}/etc/passwd ${dockerTools.fakeNss}/etc/group etc/
      chmod 644 etc/passwd etc/group
      ln -s ${coreutils}/bin/env usr/bin/env
      mkdir -m 1777 tmp
    '';
    config = {
      Cmd = ["claude"];
      Env = [
        "PATH=/bin"
        "NIX_REMOTE=daemon"
        "SSL_CERT_FILE=${cacert}/etc/ssl/certs/ca-bundle.crt"
      ];
    };
  }
