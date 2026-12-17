{
  pkgs,
  jujutsu,
  jj-upload,
  extraConfig ? [],
  ...
}:
pkgs.symlinkJoin {
  name = "jujutsu";
  paths = [jujutsu];
  buildInputs = [pkgs.makeWrapper];
  postBuild = ''
    wrapProgram $out/bin/jj --set JJ_CONFIG ${pkgs.lib.concatStringsSep ":" (["$out/.config/jujutsu/config.toml"] ++ map (f: "${f}") extraConfig)}

    mkdir -p $out/.config/jujutsu
    substitute ${./config.toml} $out/.config/jujutsu/config.toml \
      --subst-var-by jjUpload ${jj-upload}/bin/jj-upload
  '';
}
