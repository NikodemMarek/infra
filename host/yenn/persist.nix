{
  persist.users.nikodem = {
    data = {
      directories = [
        "omniverse"
        "games"
        ".screenlayout"
        {
          directory = ".secrets";
          mode = "0700";
        }
        ".local/state/jw"
      ];
    };
    generated = {
      directories = [
        ".cache"

        ".config/LM-Studio"
        ".config/LM Studio"
        ".lmstudio"

        ".config/google-chrome"

        ".local/share/zoxide"
        ".local/share/direnv"
        ".local/share/claude"
        ".local/share/mate"
        ".local/share/containers"
        ".local/share/nvim"
        ".local/share/fish"
        ".local/share/Steam"

        ".java"
        ".factorio"
      ];

      files = [
        ".ssh/known_hosts"
      ];
    };
  };
}
