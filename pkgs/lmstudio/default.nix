{
  jail,
  lmstudio,
  dataDir ? null,
}:
if dataDir == null
then lmstudio
else jail lmstudio {XDG_CONFIG_HOME = dataDir;}
