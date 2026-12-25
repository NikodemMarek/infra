{
  lib,
  rustPlatform,
  makeWrapper,
  event-bus,
  libnotify,
  xdg-utils,
  serverUrl ? "http://127.0.0.1:4388",
}:
rustPlatform.buildRustPackage {
  pname = "dashboard";
  version = "0.1.0";

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
      ./assets
      ./templates
      ./tests
    ];
  };

  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [makeWrapper];
  doCheck = false;

  postInstall = ''
    wrapProgram $out/bin/dashboard \
      --suffix PATH : ${lib.makeBinPath [event-bus libnotify xdg-utils]} \
      --set-default DASHBOARD_SERVER_URL ${lib.escapeShellArg serverUrl}
  '';

  passthru = {inherit serverUrl;};

  meta = {
    description = "Show an HTML plan in the browser and send the user's feedback back to the agent session";
    mainProgram = "dashboard";
  };
}
