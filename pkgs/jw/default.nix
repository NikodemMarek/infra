{
  lib,
  callPackage,
  runCommand,
  makeWrapper,
  jujutsu,
  fzf,
  shpool,
  direnv,
  coreutils,
  forge,
  event-bus,
  writeText,
  sessionsRoot ? "~/sessions",
  claudeConfigDir ? null,
  sandbox ? null,
  repoConfig ? {},
}:
assert lib.assertMsg (builtins.match "[~/][A-Za-z0-9._/-]*" sessionsRoot != null) "jw: sessionsRoot must be ~/... or an absolute path of [A-Za-z0-9._/-]";
assert lib.assertMsg (claudeConfigDir == null || builtins.match "/[A-Za-z0-9._/-]*" claudeConfigDir != null) "jw: claudeConfigDir must be an absolute path of [A-Za-z0-9._/-]";
let
  unwrapped = callPackage ./unwrapped.nix {inherit jujutsu;};
in
  runCommand "jw-${unwrapped.version}" {
    nativeBuildInputs = [makeWrapper];
    passthru = {inherit unwrapped;};
    inherit (unwrapped) meta;
  } ''
    install -Dm755 ${unwrapped}/bin/jw $out/bin/jw
    wrapProgram $out/bin/jw \
      --set JW_SESSIONS_ROOT '${sessionsRoot}' \
      --suffix PATH : ${lib.makeBinPath [fzf shpool direnv coreutils forge event-bus]}${lib.optionalString (claudeConfigDir != null) " --set CLAUDE_CONFIG_DIR ${claudeConfigDir}"}${lib.optionalString (sandbox != null) " --set JW_SANDBOX ${lib.getExe sandbox}"}${lib.optionalString (repoConfig != {}) " --set JW_REPO_CONFIG ${writeText "repo-config.json" (builtins.toJSON repoConfig)}"}
    install -Dm644 ${./jw.fish} $out/share/fish/vendor_functions.d/jw.fish
    install -Dm644 ${./completions.fish} $out/share/fish/vendor_completions.d/jw.fish
    substituteInPlace $out/share/fish/vendor_completions.d/jw.fish \
      --replace-fail '@sessionsRoot@' '${sessionsRoot}'
  ''
