{pkgs, ...}: {
  home = {
    packages = [pkgs.sccache];
    sessionVariables = {
      RUSTC_WRAPPER = "${pkgs.sccache}/bin/sccache";
      SCCACHE_CACHE_SIZE = "30G";
    };
    file.".gradle/init.d/build-cache.init.gradle.kts".text = ''
      gradle.startParameter.isBuildCacheEnabled = true
    '';
  };
}
