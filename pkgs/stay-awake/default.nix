{
  writeShellApplication,
  libnotify,
}:
writeShellApplication {
  name = "stay-awake";
  runtimeInputs = [libnotify];
  text = builtins.readFile ./stay-awake.sh;
}
