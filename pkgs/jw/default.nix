{
  lib,
  rustPlatform,
  makeWrapper,
  jujutsu,
  git,
  nats-server,
  fzf,
  shpool,
  direnv,
  coreutils,
  forge,
  event-bus,
  writeText,
  sessionsRoot ? "~/sessions",
  sandbox ? null,
  repoConfig ? {},
}:
assert lib.assertMsg (builtins.match "[~/][A-Za-z0-9._/-]*" sessionsRoot != null) "jw: sessionsRoot must be ~/... or an absolute path of [A-Za-z0-9._/-]";
  rustPlatform.buildRustPackage {
    pname = "jw";
    version = "0.1.0";

    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [
        ./Cargo.toml
        ./Cargo.lock
        ./src
        ./tests
      ];
    };

    cargoLock.lockFile = ./Cargo.lock;

    nativeBuildInputs = [makeWrapper];
    nativeCheckInputs = [jujutsu git nats-server];

    postInstall = ''
      wrapProgram $out/bin/jw \
        --set JW_SESSIONS_ROOT '${sessionsRoot}' \
        --suffix PATH : ${lib.makeBinPath [fzf shpool direnv coreutils forge event-bus]}${lib.optionalString (sandbox != null) " --set JW_SANDBOX ${lib.getExe sandbox}"}${lib.optionalString (repoConfig != {}) " --set JW_REPO_CONFIG ${writeText "repo-config.json" (builtins.toJSON repoConfig)}"}
      install -Dm644 ${./jw.fish} $out/share/fish/vendor_functions.d/jw.fish
      install -Dm644 ${./completions.fish} $out/share/fish/vendor_completions.d/jw.fish
      substituteInPlace $out/share/fish/vendor_completions.d/jw.fish \
        --replace-fail '@sessionsRoot@' '${sessionsRoot}'
    '';

    meta = {
      description = "Claude sessions, each in its own jj clone under one root";
      mainProgram = "jw";
    };
  }
