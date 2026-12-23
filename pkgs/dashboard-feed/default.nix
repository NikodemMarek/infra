{
  lib,
  rustPlatform,
  makeWrapper,
  nats-server,
  jw,
  tm,
  forge,
}:
rustPlatform.buildRustPackage {
  pname = "dashboard-feed";
  version = "0.1.0";

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
      (lib.fileset.maybeMissing ./tests)
    ];
  };

  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [makeWrapper];
  nativeCheckInputs = [nats-server];
  doCheck = false;

  postInstall = ''
    wrapProgram $out/bin/dashboard-feed \
      --suffix PATH : ${lib.makeBinPath [jw tm forge]}
  '';

  meta = {
    description = "Post snapshots of agent sessions, merge requests, to-dos and Claude usage to the dashboard";
    mainProgram = "dashboard-feed";
  };
}
