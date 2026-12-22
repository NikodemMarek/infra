{
  writeShellApplication,
  curl,
  jq,
}:
writeShellApplication {
  name = "phone-push";
  runtimeInputs = [
    curl
    jq
  ];
  text = ''
    if [[ -z "''${NTFY_URL:-}" ]]; then
      exit 0
    fi

    token=$(< "$NTFY_TOKEN_FILE")
    jq -c '{topic: "agents"} + .' |
      curl -fsS --max-time 10 --retry 3 --retry-connrefused \
        -H @<(printf 'Authorization: Bearer %s\n' "$token") \
        -H "Content-Type: application/json" \
        --data-binary @- \
        -- "$NTFY_URL" >/dev/null
  '';
}
