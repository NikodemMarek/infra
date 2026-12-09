{
  persist = import ./persist.nix;
  secrets = import ./secrets.nix;
  battery-notifier = import ./battery-notifier.nix;
  eso-bws-token = import ./eso-bws-token.nix;
  flux = import ./flux.nix;
  agents = import ./agents.nix;
}
