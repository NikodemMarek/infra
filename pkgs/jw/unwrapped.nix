{
  lib,
  rustPlatform,
  jujutsu,
  git,
  nats-server,
}:
rustPlatform.buildRustPackage {
  pname = "jw-unwrapped";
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

  nativeCheckInputs = [jujutsu git nats-server];
  doCheck = false;

  meta = {
    description = "Claude sessions, each in its own jj clone under one root";
    mainProgram = "jw";
  };
}
