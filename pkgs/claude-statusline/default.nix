{
  writeShellApplication,
  jq,
  git,
  coreutils,
}:
writeShellApplication {
  name = "claude-statusline";
  runtimeInputs = [
    jq
    git
    coreutils
  ];
  bashOptions = ["nounset"];
  text = builtins.readFile ./statusline.sh;
  meta.mainProgram = "claude-statusline";
}
