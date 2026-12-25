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
  dashboard,
  writeText,
  sessionsRoot ? "~/sessions",
  claudeConfigDir ? null,
  stateDir ? null,
  sandbox ? null,
  repoConfig ? {},
}: let
  absoluteOrUnset = name: dir: lib.assertMsg (dir == null || builtins.match "/[A-Za-z0-9._/-]*" dir != null) "jw: ${name} must be an absolute path of [A-Za-z0-9._/-]";
in
  assert lib.assertMsg (builtins.match "[~/][A-Za-z0-9._/-]*" sessionsRoot != null) "jw: sessionsRoot must be ~/... or an absolute path of [A-Za-z0-9._/-]";
  assert absoluteOrUnset "claudeConfigDir" claudeConfigDir;
  assert absoluteOrUnset "stateDir" stateDir;
  let
    unwrapped = callPackage ./unwrapped.nix {inherit jujutsu;};
    claude = callPackage ./claude {};
  in
    runCommand "jw-${unwrapped.version}" {
      nativeBuildInputs = [makeWrapper];
      passthru = {
        inherit unwrapped sessionsRoot;
        inherit (claude) sessionSettings;
      };
      inherit (unwrapped) meta;
    } ''
      install -Dm755 ${unwrapped}/bin/jw $out/bin/jw
      wrapProgram $out/bin/jw \
        --set JW_SESSIONS_ROOT '${sessionsRoot}' \
        --set JW_CLAUDE_FILES ${claude.files} \
        --suffix PATH : ${lib.makeBinPath [fzf shpool direnv coreutils forge event-bus dashboard]}:$out/bin ${
        if claudeConfigDir == null
        then "--unset CLAUDE_CONFIG_DIR"
        else "--set CLAUDE_CONFIG_DIR ${claudeConfigDir}"
      }${lib.optionalString (stateDir != null) " --set JW_STATE_DIR ${stateDir}"}${lib.optionalString (sandbox != null) " --set JW_SANDBOX ${lib.getExe sandbox}"}${lib.optionalString (repoConfig != {}) " --set JW_REPO_CONFIG ${writeText "repo-config.json" (builtins.toJSON repoConfig)}"}
      install -Dm644 ${./jw.fish} $out/share/fish/vendor_functions.d/jw.fish
      install -Dm644 ${./completions.fish} $out/share/fish/vendor_completions.d/jw.fish
      substituteInPlace $out/share/fish/vendor_completions.d/jw.fish \
        --replace-fail '@sessionsRoot@' '${sessionsRoot}' \
        --replace-fail '@stateDir@' '${lib.optionalString (stateDir != null) stateDir}'
    ''
