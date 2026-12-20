{
  jail,
  zathura,
  dataDir ? null,
}:
if dataDir == null
then zathura
else
  jail zathura {
    XDG_CONFIG_HOME = dataDir + "/config";
    XDG_DATA_HOME = dataDir + "/data";
  }
