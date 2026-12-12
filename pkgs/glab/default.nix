{
  jail,
  glab,
  dataDir ? null,
}:
if dataDir == null
then glab
else jail glab {GLAB_CONFIG_DIR = dataDir;}
