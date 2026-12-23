{
  lib,
  claude-code,
}:
claude-code.override {manifest = lib.importJSON ./manifest.zst.json;}
