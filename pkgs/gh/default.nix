{
  jail,
  gh,
  dataDir ? null,
}:
if dataDir == null
then gh
else jail gh {GH_CONFIG_DIR = dataDir;}
