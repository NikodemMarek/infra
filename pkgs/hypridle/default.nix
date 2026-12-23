{
  pkgs,
  lib,
  hypridle,
  suspend ? true,
  ...
}:
pkgs.symlinkJoin {
  name = "hypridle";
  paths = [hypridle];
  buildInputs = [pkgs.makeWrapper];
  postBuild = let
    extraPkgs = [pkgs.hyprlock pkgs.brightnessctl];
    configParts = [./config.conf] ++ lib.optional suspend ./suspend.conf;
  in ''
    wrapProgram $out/bin/hypridle \
        --suffix PATH : ${pkgs.lib.strings.makeBinPath extraPkgs} \
        --set XDG_CONFIG_HOME $out/.config \
        --add-flags "--config $out/config/hypridle/config.conf"

    mkdir -p $out/config/hypridle
    cat ${lib.concatStringsSep " " configParts} > $out/config/hypridle/config.conf

    mkdir -p $out/.config/hypr
    touch $out/.config/hypr/hypridle.conf
  '';
}
