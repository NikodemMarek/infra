{
  lib,
  config,
  options,
  ...
}: let
  inherit (lib) mkOption literalExpression;
  inherit (lib.types) attrsOf listOf submodule str bool;

  secret = submodule ({
    name,
    config,
    ...
  }: {
    options = {
      owner = mkOption {
        type = str;
        default = "root";
      };
      group = mkOption {
        type = str;
        default = "root";
      };
      mode = mkOption {
        type = str;
        default = "0400";
      };
      neededForUsers = mkOption {
        description = "Secret must exist before users are created";
        type = bool;
        default = false;
      };
      restartUnits = mkOption {
        description = "systemd units to restart when the secret changes";
        type = listOf str;
        default = [];
      };
      profile = mkOption {
        description = "secretspec profile that holds the secret, the host's own unless set";
        type = str;
        default = host;
        defaultText = literalExpression "config.networking.hostName";
      };
      path = mkOption {
        type = str;
        default =
          if config.neededForUsers
          then "/run/secrets-for-users/${name}"
          else "/run/secrets/${name}";
        defaultText = literalExpression ''"/run/secrets/''${name}" (or /run/secrets-for-users if neededForUsers)'';
      };
    };
  });

  host = config.networking.hostName;
  inherit ((builtins.fromTOML (builtins.readFile ../../secretspec.toml))) profiles;
  keysOf = name: lib.attrNames (profiles.${name} or {});
  keys = keysOf host;
  inventory = map lib.toLower keys;

  definedIn = name:
    lib.concatMapStringsSep ", " (def: def.file)
    (lib.filter (def: def.value ? ${name}) options.secrets.definitionsWithLocations);

  divergences = used: let
    invalid =
      map (name: "\"${name}\" ${lib.optionalString (used ? ${name}) "in ${definedIn name} "}is not a valid secret name (lowercase letters, digits and _ only)")
      (lib.filter (name: builtins.match "[a-z0-9_]+" name == null)
        (lib.unique (lib.attrNames used ++ inventory)));

    missing =
      map (name: "\"${name}\" is used by ${definedIn name} but missing from profile ${used.${name}.profile} in secretspec.toml")
      (lib.filter (name: !(lib.elem name (map lib.toLower (keysOf used.${name}.profile)))) (lib.attrNames used));

    usedByHost = lib.filter (name: used.${name}.profile == host) (lib.attrNames used);
    unused =
      map (key: "\"${key}\" in profile ${host} of secretspec.toml is not used by any module")
      (lib.filter (key: !(lib.elem (lib.toLower key) usedByHost)) keys);
  in
    invalid ++ missing ++ unused;
in {
  options.secrets = mkOption {
    description = "Secrets the host's modules use, provided as files. Names must match the host's profile in secretspec.toml";
    default = {};
    type = attrsOf secret;
    apply = used: let
      errors = divergences used;
    in
      lib.throwIf (errors != []) ''
        Secrets and secretspec.toml diverge:
        ${lib.concatMapStringsSep "\n" (e: "- ${e}") errors}''
      used;
  };
}
