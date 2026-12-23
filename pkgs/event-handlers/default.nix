{
  lib,
  callPackage,
  writeShellApplication,
  symlinkJoin,
  gawk,
  coreutils,
  event-bus,
  jw,
  dashboard,
  handlers ? ./handlers,
}: let
  notify = callPackage ./notify {};
  session-message = callPackage ./session-message {inherit notify;};
  forge = callPackage ./notice {
    inherit session-message;
    name = "forge";
    command = "${lib.getExe jw} forge-notice";
  };

  set = {
    inherit notify session-message forge;
    report = callPackage ./notice {
      inherit session-message;
      name = "report";
      command = "${lib.getExe jw} report-notice";
    };
    review = callPackage ./notice {
      inherit session-message;
      name = "review";
      command = "${lib.getExe dashboard} notice";
    };
    review-intake = writeShellApplication {
      name = "event-handler-review-intake";
      text = "exec ${lib.getExe dashboard} intake";
    };
    notify-critical = notify.override {urgency = "critical";};
    mr-review = callPackage ./mr-review {};
    mate-task = callPackage ./mate-task {inherit notify session-message;};
    task = callPackage ./task {};
    tm = callPackage ./tm {};
    usage = callPackage ./usage {};
  };

  runner = writeShellApplication {
    name = "event-handlers";
    runtimeInputs = [event-bus gawk coreutils] ++ lib.attrValues set;
    text = ''
      stop() {
        local pids
        mapfile -t pids < <(jobs -p)
        kill "''${pids[@]}" 2>/dev/null || true
      }

      trap 'stop; exit 0' TERM INT

      if awk '$1 ~ /^events\./ {found = 1} END {exit !found}' ${handlers}; then
        event-stream-ensure
      fi

      subscribers=()
      while read -r -a args; do
        event-subscribe "''${args[@]}" &
        subscribers+=("$!")
      done < <(awk '!/^[[:space:]]*(#|$)/ && !seen[$1 FS $2]++ {s[$2] = s[$2] " " $1} END {for (h in s) print h s[h]}' ${handlers})

      wait -n "''${subscribers[@]}" || true
      echo "event-handlers: a subscriber exited, restarting all" >&2
      stop
      exit 1
    '';
  };
in
  symlinkJoin {
    name = "event-handlers";
    paths = [runner];
    passthru = set // {inherit handlers;};
    meta.mainProgram = "event-handlers";
    postBuild = ''
      awk -v q="'" '
        /^[[:space:]]*(#|$)/ {next}
        NF != 2 {printf "handlers:%d: expected %s<subject> <handler>%s\n", NR, q, q > "/dev/stderr"; bad = 1}
        {n++}
        END {
          if (!n) {print "handlers: no handlers" > "/dev/stderr"; bad = 1}
          exit bad
        }
      ' ${handlers}

      while read -r h; do
        PATH=${lib.makeBinPath (lib.attrValues set)} command -v "$h" >/dev/null || {
          echo "handlers: handler $h not found" >&2
          exit 1
        }
      done < <(awk '!/^[[:space:]]*(#|$)/ {print $2}' ${handlers} | sort -u)
    '';
  }
