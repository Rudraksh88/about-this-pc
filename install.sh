#!/usr/bin/env bash
# Build and install About This PC for this user.
#
#   ./install.sh               release build (memory-capped), binary to
#                              ~/.local/bin, menu entry, example config,
#                              and the class excluded from the round-corners
#                              effect (it would outline the card's frame)
#   ./install.sh --uninstall   remove all of that (the config stays)
set -euo pipefail
cd "$(dirname "$0")"
PREFIX=${PREFIX:-$HOME/.local}
CLASS=about-this-pc

exclusions() { kreadconfig6 --file kwinrc --group Round-Corners --key Exclusions 2>/dev/null || true; }
set_exclusions() {
    kwriteconfig6 --file kwinrc --group Round-Corners --key Exclusions "$1"
    qdbus6 org.kde.KWin /KWin reconfigure >/dev/null 2>&1 || true
}

if [[ ${1:-} == --uninstall ]]; then
    rm -f "$PREFIX/bin/about-this-pc" "$PREFIX/share/applications/about-this-pc.desktop"
    cur=$(exclusions)
    if [[ ",$cur," == *",$CLASS,"* ]]; then
        new=$(tr ',' '\n' <<<"$cur" | grep -vx "$CLASS" | paste -sd, -)
        set_exclusions "$new"
    fi
    echo "Removed. Your config in ~/.config/about-this-pc is left in place."
    exit 0
fi

# Cap the build at ~60% of free memory, ~1.5 GiB per rustc job.
avail_kb=$(awk '/MemAvailable/ {print $2}' /proc/meminfo)
cap_kb=$((avail_kb * 6 / 10))
jobs=$((cap_kb / 1572864)); ((jobs < 1)) && jobs=1
CARGO_BUILD_JOBS=$jobs systemd-run --user --scope -q -p MemoryMax=${cap_kb}K -p MemorySwapMax=0 \
    cargo build --release

install -Dm755 target/release/about-this-pc "$PREFIX/bin/about-this-pc"
install -Dm644 data/about-this-pc.desktop "$PREFIX/share/applications/about-this-pc.desktop"
mkdir -p "$HOME/.config/about-this-pc"
[[ -e $HOME/.config/about-this-pc/config.toml ]] || cp config.example.toml "$HOME/.config/about-this-pc/config.toml"

# KDE-Rounded-Corners draws its outline on the window frame, a plain
# rounded rect over the squircle; leave this window alone.
if kreadconfig6 --file kwinrc --group Round-Corners --key Exclusions >/dev/null 2>&1; then
    cur=$(exclusions)
    if [[ ",$cur," != *",$CLASS,"* ]]; then
        set_exclusions "${cur:+$cur,}$CLASS"
        echo "Added $CLASS to [Round-Corners] Exclusions in kwinrc."
    fi
fi
update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true
echo "Installed $PREFIX/bin/about-this-pc. Launch \"About This PC\" from the menu or run about-this-pc."
