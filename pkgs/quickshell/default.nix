{
  pkgs,
  quickshell,
  ...
}: let
  wireguard-toggle = pkgs.writeShellScriptBin "wireguard-toggle" ''
    if ip -j link show wg0 | jq -e '.[0].flags | index("UP")' > /dev/null; then
      sudo -n /run/current-system/sw/bin/networkctl down wg0
    else
      sudo -n /run/current-system/sw/bin/networkctl up wg0
    fi
  '';
  panel-status = pkgs.writeShellScriptBin "panel-status" ''
    awake=false
    stay-awake status > /dev/null && awake=true
    wg=false
    ip -j link show wg0 2> /dev/null | jq -e '.[0].flags | index("UP")' > /dev/null && wg=true
    interfaces=$(networkctl list --json=short 2> /dev/null)
    wifi=$(jq -c 'first(.Interfaces[] | select(.Type == "wlan") | {ssid: (.SSID // ""), state: .OperationalState}) // {}' <<< "$interfaces")
    ethernet=$(jq 'any(.Interfaces[]; .Type == "ether" and .OperationalState == "routable")' <<< "$interfaces")
    read -r _ _ quality _ <<< "$(tail -n +3 /proc/net/wireless)"
    quality=''${quality%.}
    signal=$(( ''${quality:-0} * 100 / 70 ))
    rfkill=$(rfkill -J)
    wifiOn=$(jq 'any(.rfkilldevices[]; .type == "wlan" and .soft == "unblocked")' <<< "$rfkill")
    bluetooth=$(jq 'any(.rfkilldevices[]; .type == "bluetooth" and .soft == "unblocked")' <<< "$rfkill")
    devices=$(bluetoothctl devices Connected 2> /dev/null | cut -d' ' -f3- | jq -Rsc 'split("\n") | map(select(. != ""))')
    volume=$(pactl get-sink-volume @DEFAULT_SINK@ | grep -o '[0-9]*%' | head -1 | tr -d %)
    muted=false
    pactl get-sink-mute @DEFAULT_SINK@ | grep -q yes && muted=true
    brightness=$(brightnessctl -c backlight -m | cut -d, -f4 | tr -d %)
    battery=null
    for supply in /sys/class/power_supply/BAT*; do
      [ -r "$supply/capacity" ] && battery=$(jq -nc --argjson level "$(< "$supply/capacity")" --arg status "$(< "$supply/status")" '$ARGS.named')
      break
    done
    agents=$(jw session list | jq -sc 'map(select(.running and .status != "done") | {status, title: (.title // .name)})')
    tasks=$(tm list --json | jq -c 'map(select(.status != "done") | {line, status, description})')
    jq -nc \
      --argjson awake "$awake" --argjson wg "$wg" --argjson wifi "''${wifi:-"{}"}" \
      --argjson ethernet "''${ethernet:-false}" --argjson signal "$signal" --argjson wifiOn "''${wifiOn:-false}" \
      --argjson volume "''${volume:-0}" --argjson muted "$muted" --argjson brightness "''${brightness:-0}" \
      --argjson bluetooth "''${bluetooth:-false}" --argjson devices "''${devices:-[]}" --argjson battery "$battery" \
      --argjson agents "''${agents:-[]}" --argjson tasks "''${tasks:-[]}" \
      '$ARGS.named'
  '';
  extraPkgs = [
    pkgs.jq
    pkgs.gnugrep
    pkgs.iproute2
    pkgs.util-linux
    pkgs.pulseaudio
    pkgs.brightnessctl
    pkgs.bluez
    pkgs.stay-awake
    wireguard-toggle
    panel-status
  ];
in
  pkgs.symlinkJoin {
    name = "quickshell";
    paths = [quickshell];
    buildInputs = [pkgs.makeWrapper];
    inherit (quickshell) meta;
    postBuild = ''
      wrapProgram $out/bin/quickshell \
          --suffix PATH : ${pkgs.lib.strings.makeBinPath extraPkgs} \
          --add-flags "-p $out/config/quickshell/shell.qml"

      mkdir -p $out/config/quickshell
      colors=$(sed -nE 's/@define-color ([a-z0-9]+) (#[0-9a-f]+);/\1: "\2",/p' ${./colors.css} | tr -d "\n")
      substitute ${./shell.qml} $out/config/quickshell/shell.qml --replace-fail @colors@ "$colors"
    '';
  }
