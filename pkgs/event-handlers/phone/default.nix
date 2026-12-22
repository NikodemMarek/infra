{
  writeShellApplication,
  jq,
  phone-push,
}:
writeShellApplication {
  name = "event-handler-phone";
  runtimeInputs = [
    jq
    phone-push
  ];
  text = ''
    event=$(cat)

    push=$(jq -c -f ${./phone.jq} <<<"$event")
    if [[ -n "$push" ]]; then
      phone-push <<<"$push"
    fi
  '';
}
