{
  permissions = import ./permissions.nix;

  statusLine = {
    type = "command";
    command = "claude-statusline";
    refreshInterval = 30;
  };

  autoMemoryEnabled = false;
  disableClaudeAiConnectors = true;
  syncClaudeAiSkills = false;
  enableArtifact = false;
  switchModelsOnFlag = true;
  env = {
    CLAUDE_CODE_DISABLE_AUTO_MEMORY = "1";
    CLAUDE_CODE_AUTO_COMPACT_WINDOW = "300000";
  };

  hooks = {
    SessionStart = [
      {
        matcher = "compact";
        hooks = [
          {
            type = "command";
            command = "jj log --no-graph -r 'trunk()..@' 2>/dev/null; true";
            timeout = 10;
          }
        ];
      }
    ];
  };

  enabledPlugins = {
    "rust-analyzer-lsp@claude-plugins-official" = true;
  };

  attribution = {
    commit = "";
    pr = "";
  };
  includeCoAuthoredBy = false;

  model = "opus";
  effortLevel = "xhigh";
  theme = "dark";
  skipAutoPermissionPrompt = true;
  skipDangerousModePermissionPrompt = true;
  crossSessionInbound = "accept";
}
