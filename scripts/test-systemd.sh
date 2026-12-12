#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Runs the systemd unit of docs/operation.md ("Service manager") exactly as written, with a release-built binary and a
# small index file from the synthetic test data (tests/fixtures/musterstadt.csv): installs both where the unit expects
# them, starts the service, checks /api/v1/health and a search, reloads it (SIGHUP: the index is read again, the
# process stays), checks again, stops it. For a Linux host with systemd where sudo needs no password – CI (ci.yml, job
# `systemd`); it changes the system (/usr/local/bin/birdokulo, /var/lib/birdokulo, the unit), so not for a workstation.
#   scripts/test-systemd.sh <path to the birdokulo binary>
set -eu
bin="$1"
root="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
port=18095
base="http://127.0.0.1:$port/api/v1"

# The unit: the ```ini block of docs/operation.md that names birdokulo.service.
python3 - "$root/docs/operation.md" "$work/birdokulo.service" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8").read()
blocks = [b for b in re.findall(r"```ini\n(.*?)```", text, re.S) if "birdokulo.service" in b]
assert len(blocks) == 1, f"expected one systemd unit in docs/operation.md, found {len(blocks)}"
open(sys.argv[2], "w", encoding="utf-8").write(blocks[0])
PY
echo "--- the unit from docs/operation.md"
cat "$work/birdokulo.service"
data=$(sed -n 's/^ExecStart=.*--data \([^ ]*\).*/\1/p' "$work/birdokulo.service")
exe=$(sed -n 's/^ExecStart=\([^ ]*\) .*/\1/p' "$work/birdokulo.service")
test -n "$data" && test -n "$exe"

echo "--- an index file from the synthetic test data, at $data"
"$bin" index --data "$root/tests/fixtures/musterstadt.csv" --out "$work/index.birdokulo" --date be=2026-01-01
sudo install -D -m 0755 "$bin" "$exe"
sudo install -D -m 0644 "$work/index.birdokulo" "$data"
sudo install -m 0644 "$work/birdokulo.service" /etc/systemd/system/birdokulo.service
sudo systemctl daemon-reload

wait_health() {
  for _ in $(seq 1 100); do
    if curl -fsS "$base/health" >/dev/null 2>&1; then return 0; fi
    sleep 0.2
  done
  echo "::error::no answer from $base/health"
  sudo systemctl status --no-pager birdokulo || true
  sudo journalctl -u birdokulo --no-pager || true
  exit 1
}
check() {
  curl -fsS "$base/health"; echo
  answer=$(curl -fsS -G "$base/search" --data-urlencode "q=Bismarckstraße 1 Musterstadt" --data-urlencode limit=1)
  echo "$answer"
  echo "$answer" | grep -q 'Bismarckstraße' || { echo "::error::the search found nothing"; exit 1; }
}

echo "--- start"
sudo systemctl start birdokulo
wait_health
check
pid=$(systemctl show -p MainPID --value birdokulo)
echo "MainPID $pid, $(systemctl show -p MemoryCurrent birdokulo)"

echo "--- reload (SIGHUP)"
sudo systemctl reload birdokulo
sleep 1
wait_health
check
after=$(systemctl show -p MainPID --value birdokulo)
test "$(systemctl is-active birdokulo)" = active
test "$pid" = "$after" || { echo "::error::the reload restarted the process ($pid → $after)"; exit 1; }
test "$(systemctl show -p NRestarts --value birdokulo)" = 0 || { echo "::error::the service was restarted"; exit 1; }

echo "--- the sandbox as systemd rates it (for information)"
systemd-analyze security --no-pager birdokulo | tail -n 1 || true

echo "--- stop"
sudo systemctl stop birdokulo
state=$(systemctl is-active birdokulo || true)
test "$state" = inactive || { echo "::error::after stop the service is $state"; exit 1; }
sudo journalctl -u birdokulo --no-pager | tail -n 20
echo "systemd unit: started, answered, reloaded, stopped"
