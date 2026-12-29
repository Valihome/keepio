#!/bin/sh
set -eu

PUID="${PUID:-1000}"
PGID="${PGID:-1000}"

mkdir -p /data /data/thumbnails /mnt

# If started as root, map to PUID:PGID and drop privileges via gosu.
# Only /data ownership is adjusted; mounted media volumes under /mnt are never chowned.
if [ "$(id -u)" = "0" ]; then
    if [ "${PUID}" = "0" ] && [ "${PGID}" = "0" ]; then
        exec "$@"
    fi

    if ! getent group "${PGID}" >/dev/null 2>&1; then
        groupadd -o -g "${PGID}" keepio >/dev/null 2>&1 || true
    fi

    if ! getent passwd "${PUID}" >/dev/null 2>&1; then
        useradd -o -u "${PUID}" -g "${PGID}" -M -d /data -s /usr/sbin/nologin keepio >/dev/null 2>&1 || true
    fi

    chown -R "${PUID}:${PGID}" /data
    exec gosu "${PUID}:${PGID}" "$@"
fi

exec "$@"
