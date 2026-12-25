{
  lib,
  sessionsRoot,
  stateDir,
  dashboardServerUrl,
}: let
  stateRule = lib.optionalString (lib.hasPrefix "/" stateDir) "/" + stateDir;
in {
  disableBypassPermissionsMode = "disable";

  hooks.SessionStart = [
    {
      matcher = "startup|resume|clear";
      hooks = [
        {
          type = "command";
          command = "[ -z \"$AGENT_SESSION\" ] || jw session set --claude-session \"$(jq -r .session_id)\"";
          timeout = 10;
        }
      ];
    }
  ];

  permissions = {
    defaultMode = "dontAsk";

    additionalDirectories = [
      sessionsRoot
      "@knowledgeDir@"
      "~/.local/state"
      stateDir
    ];

    allow = [
      "Read"
      "Glob"
      "Grep"
      "Edit(@knowledgeFile@)"
      "Write(@knowledgeFile@)"
      "Edit(@knowledgeDir@/topics/**)"
      "Write(@knowledgeDir@/topics/**)"
      "Edit(${stateRule}/**)"
      "Write(${stateRule}/**)"

      "Bash(jw:*)"
      "Bash(tm:*)"
      "Bash(dashboard list:*)"
      "Bash(dashboard ask:*)"
      "Bash(curl -s ${dashboardServerUrl}/api/dashboard)"
      "Bash(khal list:*)"
      "Bash(khal at:*)"

      "Bash(glab mr list:*)"
      "Bash(glab mr view:*)"
      "Bash(glab mr diff:*)"
      "Bash(glab ci list:*)"
      "Bash(glab ci get:*)"
      "Bash(glab ci status:*)"
      "Bash(glab api:*)"

      "Bash(gh pr list:*)"
      "Bash(gh pr view:*)"
      "Bash(gh pr checks:*)"
      "Bash(gh pr diff:*)"
      "Bash(gh run list:*)"
      "Bash(gh run view:*)"
      "Bash(gh api:*)"

      "Bash(forge repo:*)"
      "Bash(forge pr list:*)"
      "Bash(forge pr view:*)"
      "Bash(forge pr checks:*)"
      "Bash(forge pr comments:*)"
      "Bash(forge pr drafts:*)"

      "Bash(systemctl --user list-timers:*)"
      "Bash(systemctl --user status:*)"
      "Bash(systemctl --user is-active:*)"

      "Bash(pwd)"
      "Bash(ls:*)"
      "Bash(cat:*)"
      "Bash(head:*)"
      "Bash(tail:*)"
      "Bash(grep:*)"
      "Bash(rg:*)"
      "Bash(wc:*)"
      "Bash(cut:*)"
      "Bash(tr:*)"
      "Bash(jq:*)"
      "Bash(echo:*)"
      "Bash(printf:*)"
      "Bash(date:*)"
      "Bash(test:*)"
      "Bash(rm ${stateDir}/*.away)"
    ];

    deny = [
      "Agent"
      "AskUserQuestion"

      "Bash(rg *--pre*)"

      "Bash(glab api *-X*)"
      "Bash(glab api *--method*)"
      "Bash(glab api *-f *)"
      "Bash(glab api *-F *)"
      "Bash(glab api *--field*)"
      "Bash(glab api *--raw-field*)"
      "Bash(glab api *--input*)"

      "Bash(gh api *-X*)"
      "Bash(gh api *--method*)"
      "Bash(gh api *-f *)"
      "Bash(gh api *-F *)"
      "Bash(gh api *--field*)"
      "Bash(gh api *--raw-field*)"
      "Bash(gh api *--input*)"
    ];
  };
}
