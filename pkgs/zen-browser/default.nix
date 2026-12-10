{
  jail,
  zen-browser,
  dataDir ? null,
  nativeMessagingHosts ? [],
  extraPolicies ? {},
  extraPrefs ? "",
}: let
  configured = zen-browser.override {inherit nativeMessagingHosts extraPolicies extraPrefs;};
in
  if dataDir == null
  then configured
  else jail configured {XDG_CONFIG_HOME = dataDir;}
