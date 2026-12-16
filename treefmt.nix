{pkgs, ...}: {
  projectRootFile = "flake.nix";
  programs = {
    alejandra.enable = true;
    ruff-format.enable = true;
    rustfmt = {
      enable = true;
      edition = "2021";
    };
    shfmt.enable = true;
    terraform = {
      enable = true;
      package = pkgs.opentofu;
    };
    taplo.enable = true;
    yamlfmt = {
      enable = true;
      settings.formatter.retain_line_breaks_single = true;
    };
    prettier = {
      enable = true;
      includes = ["*.json" "*.css"];
    };
    fish_indent.enable = true;
    stylua.enable = true;
  };
  settings.global.excludes = [
    ".sops.yaml"
    "*.lock"
    "*.pub"
    "*.cred"
    "*.png"
    "clusters/*/flux-system/gotk-*.yaml"
    "clusters/*/monitoring/grafana/dashboards/*.json"
  ];
}
