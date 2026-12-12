{
  lib,
  runCommand,
}: let
  skills = lib.filterAttrs (_: t: t == "directory") (builtins.readDir ./skills);
in
  runCommand "agent-skills" {} ''
    mkdir -p "$out"
    ${lib.concatMapStringsSep "\n" (n: ''cp -rL "${./skills + "/${n}"}" "$out/${n}"'') (
      lib.attrNames skills
    )}
  ''
