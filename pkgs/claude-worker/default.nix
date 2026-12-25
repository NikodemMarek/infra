{
  lib,
  claude,
  runCommand,
  dataDir ? "$HOME/.local/share/claude-worker",
}: let
  inner = claude.override {
    inherit dataDir;
    sharedDataDir = claude.dataDir;
    inherit (claude) knowledgeFile;
    alwaysUseToken = true;
    settings = builtins.removeAttrs claude.settings ["enabledPlugins"];
  };
in
  runCommand "claude-worker" {
    passthru = {inherit (inner) knowledgeFile;};
    meta.mainProgram = "claude-worker";
  } ''
    mkdir -p "$out/bin"
    ln -s ${lib.getExe inner} "$out/bin/claude-worker"
  ''
