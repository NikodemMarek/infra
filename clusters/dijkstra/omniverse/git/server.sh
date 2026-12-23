#!/bin/sh
set -eu

cat >>/etc/passwd <<'EOF'
yenn:x:1000:1000::/data:/usr/bin/git-shell
phone:x:1000:1000::/:/sbin/nologin
EOF
cat >>/etc/shadow <<'EOF'
yenn:*:::::::
phone:*:::::::
EOF

exec /usr/sbin/sshd -D -e -f /etc/vault/sshd_config
