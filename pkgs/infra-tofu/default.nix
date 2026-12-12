{
  lib,
  writeShellApplication,
  jq,
  opentofu,
  bws-project,
}: let
  keys = builtins.attrNames (builtins.fromTOML (builtins.readFile ../../secretspec.toml)).profiles.tofu;
in
  writeShellApplication {
    name = "infra-tofu";
    runtimeInputs = [bws-project jq opentofu];
    text = ''
      direct=false
      case "''${1:-}" in
        fmt | version | validate) direct=true ;;
        init)
          case " $* " in
            *" -backend=false "*) direct=true ;;
          esac
          ;;
      esac

      if ! $direct; then
        keys=(${lib.escapeShellArgs keys})

        secrets=$(bws-project tofu)

        printf '%s' "$secrets" | jq --args '
          . as $secrets
          | [$ARGS.positional[] | select(($secrets[ascii_downcase] // "") == "")] as $missing
          | if $missing != [] then error("missing or empty keys in bws project tofu: \($missing | join(", "))") else empty end
        ' "''${keys[@]}"

        while IFS= read -r -d "" pair; do
          declare -x "$pair"
        done < <(printf '%s' "$secrets" | jq -j --args '
          . as $secrets
          | $ARGS.positional[]
          | "\(.)=\($secrets[ascii_downcase])\u0000"
        ' "''${keys[@]}")
        unset secrets BWS_ACCESS_TOKEN
        export AWS_REQUEST_CHECKSUM_CALCULATION=when_required AWS_RESPONSE_CHECKSUM_VALIDATION=when_required
      fi

      exec tofu "$@"
    '';
  }
