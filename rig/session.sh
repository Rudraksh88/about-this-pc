#!/usr/bin/env bash
# Inside the nested KWin: scale 1.5, a picture behind, the app, screenshots
# idle / hovering the lights / hovering the button, then close it.
set -u
FAKE=/home/rtx/dev/surfboard-grid-rig/dropprobe/fakeinput
IMG=${IMG:-"/home/rtx/gallery-dl/reddit/TheNightFeeling/1ycajqn 04 100% Humidity in Texas.jpg"}
shot() { KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1 spectacle -b -n -f -o "$OUT/$1.png" >/dev/null 2>&1; }
kscreen-doctor output.Virtual-0.scale.1.5 > "$OUT/kscreen.log" 2>&1
sleep 1
/usr/lib/qt6/bin/qml "$R/backdrop.qml" -- "$IMG" > "$OUT/backdrop.log" 2>&1 &
sleep 2
ABOUT_THIS_PC_TRACE=1 WAYLAND_DEBUG=${WDEBUG:-0} "$BIN" --no-single > "$OUT/app.log" 2>&1 &
app=$!
sleep 2.5
shot idle
{ echo "abs 218 138"; echo "sleep 400"; } | $FAKE > "$OUT/fake.log" 2>&1
sleep 0.6
shot hover-lights
{ echo "abs 362 587"; echo "sleep 400"; } | $FAKE >> "$OUT/fake.log" 2>&1
sleep 0.6
shot hover-button
grep -E "VmRSS|VmHWM" /proc/$app/status > "$OUT/mem.txt"
cat /proc/$app/smaps_rollup >> "$OUT/mem.txt" 2>/dev/null
qdbus6 org.kde.KWin /Effects/BetterBlurDX org.kde.KWin.Effects.BetterBlurDX.surfaceShapes > "$OUT/shapes.txt" 2>&1
qdbus6 org.kde.KWin /org/kde/KWin/Effects/BetterBlurDX org.kde.KWin.Effects.BetterBlurDX.surfaceShapes >> "$OUT/shapes.txt" 2>&1
qdbus6 org.kde.KWin /org/kde/KWin/Effects/BetterBlurDX org.kde.KWin.Effects.BetterBlurDX.surfaceProbes >> "$OUT/shapes.txt" 2>&1
{ echo "abs 218 138"; echo "sleep 200"; echo "press"; echo "sleep 80"; echo "release"; echo "sleep 300"; } | $FAKE >> "$OUT/fake.log" 2>&1
sleep 1
kill -0 $app 2>/dev/null && echo "still running after close click" >> "$OUT/app.log"
kill $app 2>/dev/null
