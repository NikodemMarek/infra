{
  plugins = {
    rustaceanvim = {
      enable = true;
      settings.server.default_settings = {
        cargo = {
          buildScripts = {
            enable = true;
          };
        };
        procMacro = {
          enable = true;
        };
      };
    };
  };
}
