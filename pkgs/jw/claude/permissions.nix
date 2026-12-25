{
  allow = [
    "Bash(jj upload:*)"
    "Bash(jj stack:*)"
    "Bash(jw agent -d:*)"
    "Bash(jw agent --agent:*)"
    "Bash(jw msg:*)"
    "Bash(jw session:*)"
    "Bash(jw done:*)"
    "Bash(dashboard publish:*)"
    "Bash(dashboard list:*)"

    "Read(//run/user/*/agent-task/**)"
  ];
  deny = [
    "Agent(coder)"
    "Agent(tester)"
    "Agent(verifier)"

    "Bash(shpool attach:*)"
    "Bash(shpool --no-daemonize attach:*)"
  ];
}
