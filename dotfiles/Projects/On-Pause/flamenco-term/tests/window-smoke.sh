#!/bin/sh
# Run under a Wayland compositor after cargo build. No changes to user config.
set -eu
bin=${1:-target/debug/vesper}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export XDG_CONFIG_HOME=$tmp
mkdir -p "$tmp/vesper"
cat >"$tmp/vesper/config.toml" <<'CONFIG'
[terminal]
shell="/bin/sh"
cursor="beam"
blink=true
[font]
line_height=1.2
CONFIG
export VESPER_SCRIPT="size:840:500,wait:300,shot:$tmp/scene.ppm,output,say,find,query:needle,counts,toggle:0,counts,toggle:1,counts,toggle:2,query:need.e,counts,toggle:4,wait:220,shot:$tmp/filter.ppm,key:escape,hints,wait:100,shot:$tmp/hints.ppm,key:escape,right,wait:350,type:echo needle,wait:300,find,query:needle,toggle:3,counts,older,wait:200,key:escape,settings,shortcuts,wait:300,shot:$tmp/keys.ppm,quit"
timeout 20 "$bin" -e /bin/sh -c '
printf "\033]9;4;1;68\007\033]133;A\007prompt\r\n\033]133;C\007needle Needle needles\r\n\033]133;D;1\007"
printf "=> != ffi नमस्ते العربية 👩‍👧 🇵🇹\r\n╔═══╤═══╗ █▀▄ ░▒▓ ⣿ ⡀ \r\n"
printf "\033]8;;https://example.org\007a link\r\ncontinued\033]8;;\007 src/main.rs:42\r\n"
printf "\033_Ga=T,f=24,s=1,v=1,c=6,r=2;/wAA\033\\"
printf "\r\n\r\n\r\n\033Pq#1;2;0;100;0!50~\033\\"
sleep 20
' >"$tmp/log"
cat "$tmp/log"
grep -q 'selected Some("needle Needle needles' "$tmp/log"
grep -q 'matches Some((3, 3))' "$tmp/log"
grep -q 'matches Some((2, 2))' "$tmp/log"
grep -q 'matches Some((1, 1))' "$tmp/log"
for file in scene filter hints keys; do test -s "$tmp/$file.ppm"; done
python3 - "$tmp/scene.ppm" <<'PY'
import sys
data=open(sys.argv[1],'rb').read().split(b'\n',3)[-1]
assert data.count(bytes([255,0,0]))>150, "missing kitty image"
assert data.count(bytes([0,255,0]))>100, "missing sixel image"
PY
