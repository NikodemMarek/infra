{
  writeShellApplication,
  pipewire,
  curl,
  jq,
  coreutils,
}:
writeShellApplication {
  name = "dictate";
  runtimeInputs = [
    pipewire
    curl
    jq
    coreutils
  ];
  text = ''
    whisper_url=''${DICTATE_WHISPER_URL:-http://127.0.0.1:8178}

    wav=$(mktemp --tmpdir --suffix=.wav dictate.XXXXXX)
    trap 'rm -f "$wav"' EXIT

    pw-record --rate 16000 --channels 1 --format s16 "$wav" &
    rec=$!

    stop_rec() { kill -TERM "$rec" 2>/dev/null || true; }
    trap stop_rec INT TERM

    echo "Recording... press Enter to stop." >&2
    if { true </dev/tty; } 2>/dev/null; then
      head -n1 </dev/tty >/dev/null &
      enter=$!
      wait -n "$rec" "$enter" || true
      kill "$enter" 2>/dev/null || true
    else
      wait "$rec" || true
    fi
    stop_rec

    while kill -0 "$rec" 2>/dev/null; do
      wait "$rec" || true
    done
    trap - INT TERM

    if (($(stat -c %s "$wav") <= 44)); then
      echo "dictate: recording failed (no audio captured)" >&2
      exit 1
    fi

    echo "Transcribing..." >&2
    text=$(curl -sS --fail-with-body -F file=@"$wav" -F response_format=json "$whisper_url/inference" | jq -r 'if .error then ("dictate: server: \(.error)\n" | halt_error(1)) else .text // "" end')

    text=''${text//\[BLANK_AUDIO\]/}
    text=''${text#"''${text%%[![:space:]]*}"}
    text=''${text%"''${text##*[![:space:]]}"}

    if [[ -z "$text" ]]; then
      echo "dictate: no speech recognised" >&2
      exit 1
    fi
    printf '%s\n' "$text"
  '';
}
