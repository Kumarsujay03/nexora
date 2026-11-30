#!/usr/bin/env bash
# Start throwaway "apps" in their own app.slice scopes, so Nexora can be tested
# on real processes without touching real browsers. Stop with: tests/fake-apps.sh stop
set -euo pipefail
if [[ ${1:-} == stop ]]; then
  for u in 'app-gnome-demo\x2dbrowser-1' 'app-gnome-demo\x2dapp-2'; do systemctl --user kill --signal=KILL "$u.scope" 2>/dev/null || true; done
  exit 0
fi
hog='import sys,time
mb=int(sys.argv[1]); busy=sys.argv[2]=="busy"
b=bytearray(mb*1024*1024)
for i in range(0,len(b),4096): b[i]=1
while True:
    if busy:
        x=0
        for i in range(200000): x+=i
    else:
        time.sleep(1)'
# a "browser": main process + 4 idle tabs (renderer-looking argv) + 1 busy tab + 1 extension
systemd-run --user --scope --quiet '--unit=app-gnome-demo\x2dbrowser-1' -- bash -c "
  python3 -c '$hog' 60 idle --type=browser-main &
  python3 -c '$hog' 220 idle --type=renderer --tab=a &
  python3 -c '$hog' 180 idle --type=renderer --tab=b &
  python3 -c '$hog' 140 idle --type=renderer --tab=c &
  python3 -c '$hog' 100 idle --type=renderer --tab=d &
  python3 -c '$hog' 120 busy --type=renderer --tab=playing &
  python3 -c '$hog' 90 idle --type=renderer --extension-process &
  wait" &
# a heavy non-browser app
systemd-run --user --scope --quiet '--unit=app-gnome-demo\x2dapp-2' -- python3 -c "$hog" 450 idle &
sleep 3
echo started
