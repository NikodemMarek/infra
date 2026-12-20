{
  jail,
  libreoffice,
  dataDir ? null,
}:
if dataDir == null
then libreoffice
else jail libreoffice {XDG_CONFIG_HOME = dataDir;}
