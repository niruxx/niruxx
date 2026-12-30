#!/bin/sh
# Headless integration tests with a simulated encrypted device and temporary GTK bookmarks.
set -eu
export LC_ALL=C
cargo build --offline --locked
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
mkdir -p "$d/home/folder" "$d/home/second" "$d/bin" "$d/volume"
cat >"$d/bin/lsblk" <<'SH'
#!/bin/sh
echo '{"blockdevices":[{"path":"/dev/test","label":"Test Vault","fstype":"crypto_LUKS","type":"part"}]}'
SH
cat >"$d/bin/udisksctl" <<'SH'
#!/bin/sh
case "$1" in
unlock) test "$(cat)" = 'test key' || exit 1; echo "Unlocked /dev/test as /dev/dm-7.";;
mount) test "$3" = /dev/dm-7 || exit 1; touch "$HOME/mounted"; echo "Mounted /dev/dm-7 at $HOME/../volume";;
esac
SH
chmod +x "$d"/bin/*
export HOME="$d/home" PATH="$d/bin:$PATH" XDG_CONFIG_HOME="$d/config" XDG_DATA_HOME="$d/data" XDG_CACHE_HOME="$d/cache"
export FLAMENCO_FILES_HEADLESS=1120x840@1
export FLAMENCO_FILES_SCRIPT="wait 550; click 90 406; wait 200; type test key; key enter; wait 600; quit"
target/debug/flamenco-files "$HOME"
test -f "$HOME/mounted"
rm "$HOME/mounted"
export FLAMENCO_FILES_SCRIPT="wait 600; down 350 180; move 290 200; over 90 266; drop; wait 400; down 494 181; move 430 191; over 90 266; drop; wait 400; down 75 345; move 73 306; up; wait 400; quit"
target/debug/flamenco-files "$HOME"
cat "$XDG_CONFIG_HOME/gtk-3.0/bookmarks"
test "$(head -n1 "$XDG_CONFIG_HOME/gtk-3.0/bookmarks")" = "file://$HOME/second"
target/debug/flamenco-files --launcher-search folder | grep -q '"name":"folder"'
echo "Device, bookmark and launcher checks passed"
