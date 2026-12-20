{
  jail,
  remmina,
  dataDir ? null,
}:
if dataDir == null
then remmina
else
  jail remmina {
    XDG_CONFIG_HOME = dataDir + "/config";
    XDG_DATA_HOME = dataDir + "/data";
  }
