{
  disableBypassPermissionsMode = "disable";

  hooks.SessionStart = [
    {
      hooks = [
        {
          type = "command";
          command = "echo \"Your session name (AGENT_SESSION): $AGENT_SESSION\"";
          timeout = 10;
        }
      ];
    }
  ];

  permissions = {
    defaultMode = "dontAsk";

    additionalDirectories = [
      "@sessionsDir@"
      "@knowledgeDir@"
      "~/.local/state"
    ];

    allow = [
      "Read"
      "Glob"
      "Grep"
      "Edit(@knowledgeFile@)"
      "Write(@knowledgeFile@)"
      "Edit(~/.local/state/mate/**)"
      "Write(~/.local/state/mate/**)"

      "Bash(jw:*)"
      "Bash(tm:*)"
      "Bash(plan-review list:*)"
      "Bash(plan-review ask:*)"
      "Bash(curl -s http://127.0.0.1:4388/api/dashboard)"

      "Bash(jj log:*)"
      "Bash(jj status:*)"
      "Bash(jj st:*)"
      "Bash(jj show:*)"
      "Bash(jj diff:*)"
      "Bash(jj evolog:*)"
      "Bash(jj op log:*)"
      "Bash(jj op show:*)"
      "Bash(jj workspace list:*)"
      "Bash(jj bookmark list:*)"
      "Bash(jj file show:*)"
      "Bash(jj file list:*)"
      "Bash(jj git remote list:*)"
      "Bash(jj stack status:*)"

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

      "Bash(cd:*)"
      "Bash(pwd)"
      "Bash(ls:*)"
      "Bash(cat:*)"
      "Bash(head:*)"
      "Bash(tail:*)"
      "Bash(grep:*)"
      "Bash(rg:*)"
      "Bash(wc:*)"
      "Bash(cut:*)"
      "Bash(sort:*)"
      "Bash(tr:*)"
      "Bash(jq:*)"
      "Bash(echo:*)"
      "Bash(printf:*)"
      "Bash(date:*)"
      "Bash(test:*)"
      "Bash(rm ~/.local/state/mate/*.away)"
    ];

    deny = [
      "Agent"
      "AskUserQuestion"

      "Bash(rg *--pre*)"
      "Bash(sort *-o*)"
      "Bash(sort *--output*)"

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
