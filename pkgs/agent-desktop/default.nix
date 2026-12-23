{
  lib,
  python3Packages,
  fetchFromGitHub,
  runCommand,
  grim,
  libxkbcommon,
}: let
  library = python3Packages.buildPythonPackage rec {
    pname = "agent-desktop";
    version = "0.2.2";
    pyproject = true;

    src = fetchFromGitHub {
      owner = "FilipNowakowicz";
      repo = "agent-desktop";
      rev = "v${version}";
      hash = "sha256-gqb7xEeo6PxYqNXO81oMqnn2ZkgO1yPelYUcJbizbRE=";
    };

    postPatch = ''
      substituteInPlace pyproject.toml \
        --replace-fail 'agent-desktop-mcp = "agent_desktop.mcp_server:main"' ""
      substituteInPlace src/agent_desktop/wayland.py \
        --replace-fail 'ctypes.util.find_library("xkbcommon")' '"${lib.getLib libxkbcommon}/lib/libxkbcommon.so.0"'
    '';

    build-system = [python3Packages.hatchling];
    dependencies = with python3Packages; [
      anyio
      jeepney
      websockets
    ];
    pythonRemoveDeps = ["mcp"];

    makeWrapperArgs = [
      "--prefix"
      "PATH"
      ":"
      (lib.makeBinPath [grim])
    ];

    pythonImportsCheck = ["agent_desktop.cli"];
    doInstallCheck = true;
    installCheckPhase = ''
      runHook preInstallCheck
      env -i PYTHONPATH="$out/${python3Packages.python.sitePackages}" ${python3Packages.python.interpreter} -c \
        'from agent_desktop.wayland import Keysyms; Keysyms(0).resolve("Return")'
      $out/bin/agent-desktop --help
      runHook postInstallCheck
    '';
  };

  environment = python3Packages.python.withPackages (_: [library]);
in
  runCommand "agent-desktop-${library.version}" {
    meta = {
      description = "Separate Linux desktops for AI agents, driven from the command line";
      homepage = "https://github.com/FilipNowakowicz/agent-desktop";
      license = lib.licenses.mit;
      mainProgram = "agent-desktop";
      platforms = lib.platforms.linux;
    };
  } ''
    mkdir -p $out/bin
    ln -s ${environment}/bin/agent-desktop $out/bin/agent-desktop
  ''
