{
  dockerTools,
  buildEnv,
  writeTextDir,
  bashInteractive,
  cacert,
  claude,
  coreutils,
  git,
  jujutsu,
  jw,
  nix,
}: let
  tools = buildEnv {
    name = "agent-base-env";
    paths = [
      bashInteractive
      cacert
      claude
      coreutils
      git
      jujutsu
      jw
      nix
    ];
    pathsToLink = ["/bin" "/etc/ssl"];
  };

  nixConf = writeTextDir "etc/nix/nix.conf" ''
    experimental-features = nix-command flakes
  '';
in
  dockerTools.streamLayeredImage {
    name = "agent-base";
    includeStorePaths = false;
    contents = [tools nixConf];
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
