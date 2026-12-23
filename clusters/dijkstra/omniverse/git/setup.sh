#!/bin/sh
set -eu

host_key=/data/ssh/ssh_host_ed25519_key

chown root:root /data
chmod 0755 /data
mkdir -p /data/ssh /data/phone/vault /data/phone/test /data/phone.git /data/vault.git
chmod 0700 /data/ssh
chown 1000:1000 /data/phone/vault /data/phone/test /data/phone.git /data/vault.git

[ -s "$host_key" ] || ssh-keygen -q -t ed25519 -N "" -C "" -f "$host_key"
