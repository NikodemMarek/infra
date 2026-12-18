{
  jail,
  google-chrome,
  dataDir ? null,
}:
if dataDir == null
then google-chrome
else jail google-chrome {CHROME_CONFIG_HOME = dataDir;}
