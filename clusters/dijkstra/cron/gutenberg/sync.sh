#!/bin/sh
set -eu
DEST_DIR="${DEST_DIR:-/data/gutenberg}"
mkdir -p "$DEST_DIR"
rc=0
rsync -a --stats --timeout 600 --delete --prune-empty-dirs \
	--include='*/' \
	--include='*images-3.epub' \
	--exclude='*' \
	aleph.gutenberg.org::gutenberg-epub "$DEST_DIR" || rc=$?
if [ "$rc" -eq 24 ]; then
	rc=0
fi
exit "$rc"
