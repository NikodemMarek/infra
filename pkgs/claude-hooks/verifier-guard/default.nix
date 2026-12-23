{
  lib,
  python3Packages,
  shfmt,
}:
python3Packages.buildPythonApplication {
  pname = "verifier-guard";
  version = "0.1.0";
  pyproject = true;

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./pyproject.toml
      ./src
      ./tests
    ];
  };

  build-system = [python3Packages.setuptools];
  nativeBuildInputs = [python3Packages.mypy];

  preBuild = ''
    MYPY_CACHE_DIR="$TMPDIR/mypy" mypy
  '';

  nativeCheckInputs = [
    python3Packages.pytestCheckHook
    shfmt
  ];
  pythonImportsCheck = ["verifier_guard"];

  makeWrapperArgs = [
    "--prefix"
    "PATH"
    ":"
    (lib.makeBinPath [shfmt])
  ];

  meta = {
    description = "PreToolUse guard for the Bash tool of the verifier and tester agents";
    mainProgram = "claude-verifier-guard";
  };
}
