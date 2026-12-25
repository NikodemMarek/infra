{
  lib,
  symlinkJoin,
  writeShellApplication,
  jq,
  coreutils,
  callPackage,
}: let
  shellHook = {
    name,
    src,
    runtimeInputs,
    bashOptions ? [
      "nounset"
      "pipefail"
    ],
  }:
    writeShellApplication {
      inherit name runtimeInputs bashOptions;
      text = builtins.readFile src;
    };

  guardWrites = shellHook {
    bashOptions = [
      "errexit"
      "nounset"
      "pipefail"
    ];
    name = "claude-guard-writes";
    src = ./guard-writes.sh;
    runtimeInputs = [
      jq
      coreutils
    ];
  };

  verifierGuard = callPackage ./verifier-guard {};

  coderGuard = shellHook {
    bashOptions = [
      "errexit"
      "nounset"
      "pipefail"
    ];
    name = "claude-coder-guard";
    src = ./coder-bash-guard.sh;
    runtimeInputs = [
      jq
    ];
  };

  mcpDefaults = shellHook {
    name = "claude-mcp-defaults";
    src = ./mcp-defaults.sh;
    runtimeInputs = [
      jq
      coreutils
    ];
  };
in
  symlinkJoin {
    name = "claude-hooks";
    paths = [
      guardWrites
      verifierGuard
      coderGuard
      mcpDefaults
    ];

    meta = {
      description = "Claude Code hook commands: write/bash guards, project MCP servers seeded as disabled";
      platforms = lib.platforms.unix;
    };
  }
