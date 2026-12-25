{
  lib,
  runCommand,
  writeText,
  writeShellApplication,
  jq,
  coreutils,
  claude-statusline,
}: let
  shellHook = {
    name,
    src,
    runtimeInputs,
  }:
    writeShellApplication {
      inherit name runtimeInputs;
      bashOptions = [
        "nounset"
        "pipefail"
      ];
      text = builtins.readFile src;
    };

  statusHook = shellHook {
    name = "claude-status-hook";
    src = ./status-hook.sh;
    runtimeInputs = [
      jq
      coreutils
    ];
  };

  stopHook = shellHook {
    name = "claude-stop-hook";
    src = ./stop-hook.sh;
    runtimeInputs = [
      jq
      coreutils
      statusHook
    ];
  };

  statusline = writeShellApplication {
    name = "jw-statusline";
    runtimeInputs = [
      jq
      coreutils
      claude-statusline
    ];
    bashOptions = ["nounset"];
    text = builtins.readFile ./statusline.sh;
  };

  run = command: {
    hooks = [
      {
        type = "command";
        inherit command;
        timeout = 10;
      }
    ];
  };
  runOn = matcher: command: run command // {inherit matcher;};
  reportStatus = state: "${lib.getExe statusHook} ${state} || true";

  sessionSettings = {
    statusLine = {
      type = "command";
      command = lib.getExe statusline;
      refreshInterval = 30;
    };

    hooks = {
      SessionStart = [
        (run "echo \"Your session name (AGENT_SESSION): $AGENT_SESSION\"")
        (runOn "compact" "[ -n \"$AGENT_SESSION\" ] && jw session get 2>/dev/null; true")
        (runOn "startup|resume|clear" (reportStatus "idle"))
      ];
      PermissionRequest = [(run (reportStatus "waiting"))];
      PostToolUse = [(run (reportStatus "busy"))];
      PostToolUseFailure = [(run (reportStatus "busy"))];
      Notification = [(runOn "idle_prompt" (reportStatus "idle"))];
      Stop = [(run "${lib.getExe stopHook} || true")];
      StopFailure = [(runOn "rate_limit|billing_error" (reportStatus "limited"))];
      UserPromptSubmit = [(run (reportStatus "busy"))];
    };
  };

  permissions = import ./permissions.nix;
  json = name: value: writeText name (builtins.toJSON value);
in {
  inherit sessionSettings;

  files = runCommand "jw-claude-files" {} ''
    mkdir "$out"
    cp ${json "session.json" (sessionSettings // {permissions = {inherit (permissions) deny;};})} "$out/session.json"
    cp ${json "coordinator.json" (sessionSettings // {inherit permissions;})} "$out/coordinator.json"
    cp ${./coordinator.md} "$out/coordinator.md"
    cp -r ${./plugin} "$out/plugin"
  '';
}
