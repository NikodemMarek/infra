{
  persist.users.nikodem = {
    data = {
      directories = [
        "omniverse"
        {
          directory = ".secrets";
          mode = "0700";
        }
        ".local/state/jw"
      ];
    };
    generated = {
      directories = [
        ".lmstudio"

        ".local/share/claude"
        ".local/share/mate"
        ".local/share/containers"
        ".local/share/fish"
        ".local/share/Steam"

        ".factorio"
      ];
    };
  };
}
