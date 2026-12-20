{
  jail,
  mpv,
  dataDir ? null,
}:
if dataDir == null
then mpv
else jail mpv {MPV_HOME = dataDir;}
