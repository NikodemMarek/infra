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
        hooks = [
          {
            type = "command";
            command = "echo \"Your session name (AGENT_SESSION): $AGENT_SESSION\"";
            timeout = 10;
          }
        ];
      }
      {
        matcher = "compact";
        hooks = [
          {
            type = "command";
            command = "jj log --no-graph -r 'trunk()..@' 2>/dev/null; [ -n \"$AGENT_SESSION\" ] && jw session get 2>/dev/null; true";
            timeout = 10;
          }
        ];
      }
      {
        matcher = "startup|resume|clear";
        hooks = [
          {
            type = "command";
            command = "claude-status-hook idle || true";
            timeout = 10;
          }
        ];
      }
    ];
    PermissionRequest = [
      {
        hooks = [
          {
            type = "command";
            command = "claude-status-hook waiting || true";
            timeout = 10;
          }
        ];
      }
    ];
    PostToolUse = [
      {
        hooks = [
          {
            type = "command";
            command = "claude-status-hook busy || true";
            timeout = 10;
          }
        ];
      }
    ];
    PostToolUseFailure = [
      {
        hooks = [
          {
            type = "command";
            command = "claude-status-hook busy || true";
            timeout = 10;
          }
        ];
      }
    ];
    Notification = [
      {
        matcher = "idle_prompt";
        hooks = [
          {
            type = "command";
            command = "claude-status-hook idle || true";
            timeout = 10;
          }
        ];
      }
    ];
    Stop = [
      {
        hooks = [
          {
            type = "command";
            command = "claude-stop-hook || true";
            timeout = 10;
          }
        ];
      }
    ];
    StopFailure = [
      {
        matcher = "rate_limit|billing_error";
        hooks = [
          {
            type = "command";
            command = "claude-status-hook limited || true";
            timeout = 10;
          }
        ];
      }
    ];
    UserPromptSubmit = [
      {
        hooks = [
          {
            type = "command";
            command = "claude-status-hook busy || true";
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

  effortLevel = "xhigh";
  theme = "dark";
  skipAutoPermissionPrompt = true;
  skipDangerousModePermissionPrompt = true;
  crossSessionInbound = "accept";
}
