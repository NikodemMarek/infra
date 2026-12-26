{
  jail,
  wrapFirefox,
  zen-browser,
  dataDir ? null,
  extraPolicies ? {},
  extraPrefs ? "",
}: let
  configured = wrapFirefox zen-browser.unwrapped {
    inherit (zen-browser) pname version;
    inherit extraPolicies extraPrefs;
  };
in
  if dataDir == null
  then configured
  else jail configured {XDG_CONFIG_HOME = dataDir;}
