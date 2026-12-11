{
  writeShellApplication,
  jq,
  tm,
}:
# event handler: a forge.merged event with a task (the session's work is finished) ticks
# that task done in $TM_FILE. The task text is a unique substring of an open task.
writeShellApplication {
  name = "event-handler-tm";
  runtimeInputs = [jq tm];
  text = ''
    task=$(jq -r '.task | strings')
    [[ -n "$task" ]] || exit 0
    exec tm "done" -- "$task"
  '';
}
