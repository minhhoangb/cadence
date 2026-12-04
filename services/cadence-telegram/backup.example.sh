#!/bin/sh
# Review only; run with relay-backup + age installed, persistent encrypted backup
# storage and a node-exporter textfile directory accessible to the backup user.
# AGE_RECIPIENT is a public encryption recipient, never a private key.
set -eu
umask 077
: "${RELAY_DATABASE:?}" "${BACKUP_DIR:?}" "${AGE_RECIPIENT:?}" "${METRIC_DIR:?}"
case "$BACKUP_DIR" in /*) ;; *) exit 2;; esac
case "$METRIC_DIR" in /*) ;; *) exit 2;; esac
stage=$(mktemp -d "$BACKUP_DIR/.relay-backup.XXXXXX")
trap 'rm -f "$stage/plain.sqlite3" "$stage/encrypted.age"; rmdir "$stage"' EXIT HUP INT TERM
export RELAY_BACKUP_DESTINATION="$stage/plain.sqlite3"
relay-backup
age -r "$AGE_RECIPIENT" -o "$stage/encrypted.age" "$RELAY_BACKUP_DESTINATION"
test -s "$stage/encrypted.age"
stamp=$(date -u +%Y%m%dT%H%M%SZ)
mv "$stage/encrypted.age" "$BACKUP_DIR/relay-$stamp.sqlite3.age"
printf 'cadence_relay_backup_success_timestamp_seconds %s\n' "$(date +%s)" > "$METRIC_DIR/relay-backup.prom.tmp"
mv "$METRIC_DIR/relay-backup.prom.tmp" "$METRIC_DIR/relay-backup.prom"
# Schedule daily with the host scheduler; add encrypted off-host transfer and
# independently verify decryption/restore before enabling production delivery.
