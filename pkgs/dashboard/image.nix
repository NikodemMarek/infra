{
  lib,
  dockerTools,
  dashboard,
}:
dockerTools.streamLayeredImage {
  name = "dashboard";
  config = {
    Entrypoint = [(lib.getExe dashboard) "serve"];
    Env = ["HOME=/state" "XDG_CONFIG_HOME=/state" "XDG_STATE_HOME=/state"];
  };
}
