#!/usr/bin/env bash
# Draw the README's screenshots into docs/screenshots, without a window and
# without touching your files or settings. Needs ffmpeg for the sample pictures.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
bin="${CARGO_TARGET_DIR:-$root/target}/release/flamenco-files"
[ -x "$bin" ] || { echo "run make first" >&2; exit 1; }
out="$root/docs/screenshots"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$out" "$tmp"/{run,.config/flamenco,Desktop,Documents,Downloads,Music,Videos,Pictures,Projects/Flamenco}
chmod 700 "$tmp/run"
for d in Desktop Documents Music Pictures Videos; do echo "XDG_${d^^}_DIR=\"\$HOME/$d\""; done > "$tmp/.config/user-dirs.dirs"
echo 'XDG_DOWNLOAD_DIR="$HOME/Downloads"' >> "$tmp/.config/user-dirs.dirs"

cd "$tmp/Projects/Flamenco"
for f in assets:24 config:8 docs:12 packages:31 scripts:17 src:46; do
    mkdir "${f%:*}"
    for i in $(seq "${f#*:}"); do echo "$i" > "${f%:*}/note $i.txt"; done
done
head -c 4200 /dev/zero > README.md; head -c 35149 /dev/zero > LICENSE
head -c 900 /dev/zero > build.sh; head -c 640 /dev/zero > settings.json
i=0
for c in "897bff:140a2c" "c58cff:1b1030" "5e7bff:0a1030" "ff9ecf:3a1450" "b9adff:4b3f8f" "7be0ff:1a1440"; do
    i=$((i + 1))
    ffmpeg -loglevel error -f lavfi -i "gradients=s=1280x860:c0=0x${c%:*}:c1=0x${c#*:}:seed=$i:duration=1" -frames:v 1 "$tmp/Pictures/Dusk $i.png"
done

settings() { echo "{\"appearance\":{\"palette\":\"noir\",\"accentOverride\":\"#897bff\",\"mode\":\"$1\"}}" > "$tmp/.config/flamenco/settings.json"; }
shot() { # name, script, folder
    env -i PATH="$PATH" HOME="$tmp" XDG_RUNTIME_DIR="$tmp/run" FLAMENCO_FILES_HEADLESS=1240x720@2 \
        FLAMENCO_FILES_SCRIPT="wait 900; $2; shot $out/$1.png; quit" timeout 30 "$bin" "$3" 2>/dev/null
}
here="$tmp/Projects/Flamenco"
settings dark
shot grid "click 333 200; wait 100; move 700 600; wait 600" "$here"
shot menu "right 495 200; wait 200; move 560 258; wait 600" "$here"
shot list "key ctrl+t; wait 300; key ctrl+2; click 600 300; wait 700" "$here"
rm "$tmp/.config/flamenco/files.json"
shot pictures "click 495 200; wait 700" "$tmp/Pictures"
shot properties "click 333 200; key alt+enter; wait 900" "$here"
shot shortcuts "key f1; wait 800" "$here"
settings light
shot light "click 333 200; wait 100; move 700 600; wait 600" "$here"
ls "$out"
