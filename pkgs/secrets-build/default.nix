{
  writeShellApplication,
  jq,
  mkpasswd,
  openssh,
  sops,
  ssh-to-age,
  bws-project,
}:
writeShellApplication {
  name = "secrets-build";
  runtimeInputs = [bws-project jq mkpasswd openssh sops ssh-to-age];
  text = ''
    shopt -s inherit_errexit

    if [ "$#" -lt 2 ]; then
      echo "usage: secrets-build outdir host..."
      exit 1
    fi

    secret() { printf '%s' "$1" | jq -r --arg k "$2" '.[$k]'; }

    pubkey() { cut -d' ' -f1-2 "$@"; }

    sops_recipient() { sed -n "s/.*&$1 \(age1[0-9a-z]*\).*/\1/p" .sops.yaml; }

    fetch_secrets() {
      local profile_of profiles p names part parts=""
      profile_of=$(nix eval --json ".#nixosConfigurations.$1.config.secrets" --apply 'builtins.mapAttrs (_: s: s.profile)')
      profiles=$(printf '%s' "$profile_of" | jq -r '[.[]] | unique[]')
      for p in $profiles; do
        names=$(printf '%s' "$profile_of" | jq -c --arg p "$p" '[to_entries[] | select(.value == $p) | .key]')
        part=$(printf '%s' "$hosts" | jq --arg p "$p" --argjson names "$names" -f ${./select-secrets.jq}) || {
          echo "$1: profile $p" >&2
          exit 1
        }
        parts+=$part$'\n'
      done
      printf '%s' "$parts" | jq -s 'add // {}'
    }

    pub_file() {
      case $2 in
        host_ssh_ed25519_priv) echo "host/$1/ssh_host_ed25519_key.pub" ;;
        users_*_ssh_id_ed25519)
          local user=''${2#users_}
          echo "host/$1/user_''${user%_ssh_id_ed25519}_ssh_id_ed25519.pub"
          ;;
      esac
    }

    check_ssh_keys() {
      local key file
      for key in $(printf '%s' "$2" | jq -r 'keys[] | select(. == "host_ssh_ed25519_priv" or test("^users_.+_ssh_id_ed25519$"))'); do
        file=$(pub_file "$1" "$key")
        if [ "$(secret "$2" "$key" | ssh-keygen -y -f /dev/stdin | pubkey)" != "$(pubkey "$file" 2> /dev/null || true)" ]; then
          echo "$1: $key in bws does not match $file" >&2
          exit 1
        fi
      done
    }

    check_sops_identity() {
      local have want
      have=$(ssh-to-age < "host/$1/ssh_host_ed25519_key.pub")
      want=$(sops_recipient "$1")
      if [ "$have" != "$want" ]; then
        echo "$1: host key is $have, but .sops.yaml has ''${want:-nothing}" >&2
        exit 1
      fi
    }

    hash_passwords() {
      local json=$1 key hash
      for key in $(printf '%s' "$json" | jq -r 'keys[] | select(test("^users_.+_password$"))'); do
        hash=$(secret "$json" "$key" | mkpasswd -s)
        json=$(printf '%s' "$json" | HASH=$hash jq --arg k "$key" '.[$k] = env.HASH')
      done
      printf '%s' "$json"
    }

    encrypt() {
      printf '%s' "$2" | sops encrypt --input-type json --output-type yaml \
        --filename-override "host/$1/secrets.yaml" /dev/stdin
    }

    outdir=$1
    shift
    mkdir -p "$outdir"
    chmod 700 "$outdir"

    hosts=$(bws-project hosts)

    for h in "$@"; do
      json=$(fetch_secrets "$h")
      check_ssh_keys "$h" "$json"
      check_sops_identity "$h"
      json=$(hash_passwords "$json")
      encrypt "$h" "$json" > "$outdir/.$h.yaml.tmp"
      mv "$outdir/.$h.yaml.tmp" "$outdir/$h.yaml"
    done
  '';
}
