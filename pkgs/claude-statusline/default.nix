{
  writeShellApplication,
  jq,
  jw,
  git,
  coreutils,
  event-bus,
}:
writeShellApplication {
  name = "claude-statusline";
  runtimeInputs = [
    jq
    jw
    git
    coreutils
    event-bus
  ];
  bashOptions = ["nounset"];
  text = builtins.readFile ./statusline.sh;
  meta.mainProgram = "claude-statusline";
}
