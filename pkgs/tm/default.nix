{
  lib,
  rustPlatform,
}:
rustPlatform.buildRustPackage {
  pname = "tm";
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
    description = "CLI for a markdown task list";
    mainProgram = "tm";
  };
}
