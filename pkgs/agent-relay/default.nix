{
  lib,
  rustPlatform,
}:
rustPlatform.buildRustPackage {
  pname = "agent-relay";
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

  doCheck = false;

  meta = {
    description = "Relay that lets a sandboxed agent session reach jw, events and dashboard";
    mainProgram = "agent-relay";
  };
}
