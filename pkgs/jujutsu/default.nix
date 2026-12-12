{
  pkgs,
  jujutsu,
  jj-upload,
  ...
}:
pkgs.symlinkJoin {
  name = "jujutsu";
  paths = [jujutsu];
  buildInputs = [pkgs.makeWrapper];
  postBuild = ''
    wrapProgram $out/bin/jj --set JJ_CONFIG $out/.config/jujutsu/config.toml

    mkdir -p $out/.config/jujutsu
    substitute ${./config.toml} $out/.config/jujutsu/config.toml \
      --subst-var-by jjUpload ${jj-upload}/bin/jj-upload
  '';
}
