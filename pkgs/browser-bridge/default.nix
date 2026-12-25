{
  stdenvNoCC,
  writers,
  zip,
  dashboard,
  dashboardPublicUrl ? dashboard.serverUrl,
}: let
  host = writers.writePython3Bin "browser-bridge-host" {} (
    builtins.replaceStrings
    ["@dashboardServerUrl@" "@dashboardPublicUrl@"]
    [dashboard.serverUrl dashboardPublicUrl]
    (builtins.readFile ./browser-bridge-host.py)
  );
in
  stdenvNoCC.mkDerivation {
    pname = "browser-bridge";
    version = "1.1";
    src = ./extension;
    nativeBuildInputs = [zip];
    dontConfigure = true;

    buildPhase = ''
      runHook preBuild
      find . -exec touch -d @315532800 {} +
      find . -type f -printf '%P\n' | sort | zip -X -q browser-bridge.xpi -@
      runHook postBuild
    '';

    installPhase = ''
      runHook preInstall
      install -Dm644 browser-bridge.xpi $out/share/browser-bridge/browser-bridge.xpi
      mkdir -p $out/bin $out/lib/mozilla/native-messaging-hosts
      ln -s ${host}/bin/browser-bridge-host $out/bin/browser-bridge-host
      cat > $out/lib/mozilla/native-messaging-hosts/browser_bridge.json <<EOF
      {
        "name": "browser_bridge",
        "description": "Runs desktop actions for the browser-bridge extension",
        "path": "$out/bin/browser-bridge-host",
        "type": "stdio",
        "allowed_extensions": ["browser-bridge@nikodemmarek.github.io"]
      }
      EOF
      runHook postInstall
    '';

    meta.mainProgram = "browser-bridge-host";
  }
