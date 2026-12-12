{
  jail,
  bitwarden-cli,
  dataDir ? null,
}:
if dataDir == null
then bitwarden-cli
else jail bitwarden-cli {BITWARDENCLI_APPDATA_DIR = dataDir;}
