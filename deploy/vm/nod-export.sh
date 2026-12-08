#!/usr/bin/env bash
# Export Nod from its Docker host to stdout, for `nodctl import` on the Nod VM. Run as root on that host; pipe it,
# never save it: the stream carries Nod's data and secrets.
#
#   nod-export.sh online    consistent copy while Nod keeps running (SQLite online backup), for the rehearsal
#   nod-export.sh stop      stop the container first and leave it stopped (restart policy holds), for cutover
#
# NOD_CONTAINER names the container (default nod).
#
# Contents: the exact nod-server binary from the running image, Nod's /data (database and audit files), each
# other mounted directory (secrets), the container's environment and a map of its mount points.
# It changes nothing on the host except, with `stop`, stopping the container. Its data stays where it is.
set -euo pipefail
umask 077
mode=${1:-}
case $mode in online|stop) ;; *) echo "usage: nod-export.sh online|stop" >&2; exit 1;; esac
[ -t 1 ] && { echo "Pipe this into the Nod VM; it writes secrets to stdout." >&2; exit 1; }
C=${NOD_CONTAINER:-nod}
docker inspect $C >/dev/null
stage=$(mktemp -d "${NOD_EXPORT_TMP:-/root}/nod-export.XXXXXX")
trap 'rm -rf "$stage"' EXIT

docker cp $C:/usr/local/bin/nod-server - | tar -x -C "$stage"
docker inspect $C --format '{{json .Config.Env}}' > "$stage/env.json"
data=$(docker inspect $C --format '{{range .Mounts}}{{if eq .Destination "/data"}}{{.Source}}{{end}}{{end}}')
[ -f "$data/nod.sqlite" ] || { echo "No nod.sqlite under the /data mount." >&2; exit 1; }

if [ "$mode" = stop ]; then
    echo "stopping container $C (its data stays on this host)" >&2
    docker stop $C >/dev/null
fi
mkdir "$stage/data"
python3 -I - "$data" "$stage/data" "$mode" <<'PY'
import os, shutil, sqlite3, sys
src, dst, mode = sys.argv[1:]
for n in os.listdir(src):
    p = os.path.join(src, n)
    if n.startswith('nod.sqlite'):
        continue
    (shutil.copytree if os.path.isdir(p) else shutil.copy2)(p, os.path.join(dst, n))
s = sqlite3.connect(os.path.join(src, 'nod.sqlite'))
d = sqlite3.connect(os.path.join(dst, 'nod.sqlite'))
s.backup(d)
d.execute('pragma journal_mode=wal')
print('database: %d cards, integrity %s' % (d.execute('select count(*) from requests').fetchone()[0],
      d.execute('pragma integrity_check').fetchone()[0]), file=sys.stderr)
d.close(); s.close()
PY

n=0
docker inspect $C --format '{{range .Mounts}}{{.Destination}}{{"\t"}}{{.Source}}{{"\n"}}{{end}}' | while IFS=$'\t' read -r dest src; do
    [ -n "$dest" ] && [ "$dest" != /data ] || continue
    n=$((n + 1))
    mkdir -p "$stage/mounts/$n"
    if [ -d "$src" ]; then
        cp -a "$src/." "$stage/mounts/$n/"; printf '%s\t%s\n' "$dest" "$n" >> "$stage/mounts.tsv"
    else
        cp -a "$src" "$stage/mounts/$n/"; printf '%s\t%s\n' "$dest" "$n/$(basename "$src")" >> "$stage/mounts.tsv"
    fi
done
echo "export: binary, data, $(wc -l < "$stage/mounts.tsv" 2>/dev/null || echo 0) other mounts, environment" >&2
tar -C "$stage" -czf - .
