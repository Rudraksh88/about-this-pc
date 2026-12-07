#!/usr/bin/env bash
# Headless KWin (private D-Bus and Wayland socket) with a copy of the live
# kwinrc, so Better Blur DX and the other effects behave as on the desktop
# without touching the session. Usage: run.sh OUT-DIR [session-script]
set -u
R=$(cd "$(dirname "$0")" && pwd)
OUT=$(realpath -m "${1:?out dir}")
SESSION=${2:-$R/session.sh}
mkdir -p "$OUT/config"
cp ~/.config/kwinrc ~/.config/kdeglobals "$OUT/config/" 2>/dev/null
# The app's class in the round-corners exclusions (install.sh does the same).
python3 -I - "$OUT/config/kwinrc" <<'PY'
import sys, re
p = sys.argv[1]; lines = open(p).read().split('\n'); sec = ''
for i, l in enumerate(lines):
    if l.startswith('['):
        sec = l
    elif sec == '[Round-Corners]' and l.startswith('Exclusions=') and 'about-this-pc' not in l:
        lines[i] = l + ',about-this-pc'
open(p, 'w').write('\n'.join(lines))
PY
# Put the card at a known spot: logical (200, 120).
cat > "$OUT/config/kwinrulesrc" <<'RULES'
[General]
count=1
rules=atp

[atp]
Description=about-this-pc test placement
wmclass=about-this-pc
wmclassmatch=1
position=200,120
positionrule=2
RULES
export OUT R XDG_CONFIG_HOME=$OUT/config BIN=${BIN:-$R/../target/debug/about-this-pc}
unset WAYLAND_DISPLAY DISPLAY
timeout 150 dbus-run-session -- kwin_wayland --virtual --socket atp-nested-0 \
    --width 2880 --height 1800 --exit-with-session "$SESSION" > "$OUT/kwin.log" 2>&1
echo "kwin rc=$?"
