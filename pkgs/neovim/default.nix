{
  pkgs,
  nixvim,
}:
nixvim.makeNixvimWithModule {
  inherit pkgs;
  module = import ./config;
}
