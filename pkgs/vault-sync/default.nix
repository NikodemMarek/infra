{
  coreutils,
  findutils,
  git,
  gnused,
  openssh,
  writeShellApplication,
  device ? "yenn",
}: let
  server = ../../clusters/dijkstra/omniverse/git;
in
  writeShellApplication {
    name = "vault-sync";
    runtimeInputs = [coreutils findutils git gnused openssh];
    runtimeEnv = {
      VAULT_DEVICE = device;
      VAULT_IGNORE = "${server}/gitignore";
    };
    text = builtins.readFile "${server}/vault-sync.sh";
  }
