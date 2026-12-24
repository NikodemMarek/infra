{
  persist.users.nikodem = {
    data = {
      directories = [
        "omniverse"
        {
          directory = ".secrets";
          mode = "0700";
        }
      ];
    };
    generated = {
      directories = [
        ".lmstudio"

        ".local/share/containers"
        ".local/share/fish"
        ".local/share/Steam"

        ".factorio"
      ];
    };
  };
}
