{
  jail,
  lutris,
  dataDir ? null,
}:
if dataDir == null
then lutris
else
  jail lutris {
    XDG_CONFIG_HOME = dataDir + "/config";
    XDG_DATA_HOME = dataDir + "/data";
  }
