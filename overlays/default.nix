{inputs, ...}: {
  additions = final: prev:
    import ../pkgs {
      pkgs = final;
      inherit prev;
    };

  inputs-packages = _: prev: {
    inherit (inputs.hyprland.packages.${prev.stdenv.hostPlatform.system}) hyprland xdg-desktop-portal-hyprland;
    neovim = inputs.neovim.packages.${prev.stdenv.hostPlatform.system}.default;
    inherit (inputs.zen-browser.packages.${prev.stdenv.hostPlatform.system}) zen-browser;
    inherit (inputs.outlay.packages.${prev.stdenv.hostPlatform.system}) outlay;
  };

  deploy-rs = final: prev: {
    deploy-rs = {
      inherit (prev) deploy-rs;
      inherit ((inputs.deploy-rs.overlays.default final prev).deploy-rs) lib;
    };
  };
}
