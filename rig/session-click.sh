#!/usr/bin/env bash
# Inside the nested KWin: dark appearance pinned; hover and click the
# button (its command must get an activation token), click the link, click
# the backdrop (inactive look), then close with the red light.
set -u
FAKE=/home/rtx/dev/surfboard-grid-rig/dropprobe/fakeinput
IMG=${IMG:-/home/rtx/Downloads/jason-d-bcrC_ROqZhU-unsplash.jpg}
shot() { KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1 spectacle -b -n -f -o "$OUT/$1.png" >/dev/null 2>&1; }
kscreen-doctor output.Virtual-0.scale.1.5 > "$OUT/kscreen.log" 2>&1
sleep 1
/usr/lib/qt6/bin/qml "$R/backdrop.qml" -- "$IMG" > "$OUT/backdrop.log" 2>&1 &
sleep 2
ABOUT_THIS_PC_TRACE=1 WAYLAND_DEBUG=${WDEBUG:-0} "$BIN" --no-single --config "$R/test-config.toml" > "$OUT/app.log" 2>&1 &
app=$!
sleep 2.5
{ echo "abs 362 590"; echo "sleep 300"; } | $FAKE > "$OUT/fake.log" 2>&1
shot hover-button
{ echo "abs 362 590"; echo "sleep 100"; echo "press"; echo "sleep 80"; echo "release"; echo "sleep 600"; } | $FAKE >> "$OUT/fake.log" 2>&1
# The link: centred, first footer line.
{ echo "abs 362 625"; echo "sleep 200"; echo "press"; echo "sleep 60"; echo "release"; echo "sleep 400"; } | $FAKE >> "$OUT/fake.log" 2>&1
shot hover-link
# Another window takes focus: the window goes inactive.
/usr/lib/qt6/bin/qml "$R/focus.qml" > /dev/null 2>&1 &
thief=$!
sleep 1.5
shot inactive
grep -E "^(Rss|Pss|Pss_Anon|Pss_File|Pss_Shmem):" /proc/$app/smaps_rollup > "$OUT/mem.txt"
kill $thief
sleep 0.5
# Close with the red light (its first click also activates the window).
{ echo "abs 218 138"; echo "sleep 300"; echo "press"; echo "sleep 60"; echo "release"; echo "sleep 300"; echo "press"; echo "sleep 60"; echo "release"; echo "sleep 500"; } | $FAKE >> "$OUT/fake.log" 2>&1
sleep 0.5
if kill -0 $app 2>/dev/null; then echo "STILL RUNNING after close click" >> "$OUT/app.log"; kill $app; else echo "closed by the red light" >> "$OUT/app.log"; fi
