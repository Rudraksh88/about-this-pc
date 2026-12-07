#!/usr/bin/env bash
# Inside the nested KWin: start the app, let it settle, dump its mappings.
set -u
kscreen-doctor output.Virtual-0.scale.1.5 > /dev/null 2>&1
sleep 1
ABOUT_THIS_PC_TRACE=1 "$BIN" --no-single ${ARGS:-} > "$OUT/app.log" 2>&1 &
app=$!
sleep 3
cat /proc/$app/smaps > "$OUT/smaps.txt"
cat /proc/$app/smaps_rollup > "$OUT/rollup.txt"
ls /proc/$app/task | wc -l > "$OUT/threads.txt"
kill $app
