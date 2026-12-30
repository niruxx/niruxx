#!/bin/sh
set -eu
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export XDG_STATE_HOME="$tmp/state" TERMINFO="$tmp/terminfo" PATH="$tmp:$PATH"
cat >"$tmp/ssh" <<'SH'
#!/bin/sh
set -eu
[ "$1" = test.example ]
if [ "$#" = 2 ]; then
    tic -x -o "$TERMINFO" -
    echo installed
else
    echo "$TERM"
fi
SH
chmod +x "$tmp/ssh"
result=$(printf 'y\n' | data/vesper-ssh test.example)
test "$result" = "$(printf 'installed\nvesper')"
test "$(data/vesper-ssh test.example </dev/null)" = vesper
infocmp -x vesper >/dev/null
bash --noprofile --norc -ic 'source data/shell/vesper.bash; false; __vesper_prompt; printf "%s" "$PS0"' </dev/null >"$tmp/marks" 2>/dev/null
grep -q '133;D;1' "$tmp/marks"
grep -q '7;file://' "$tmp/marks"
grep -q '133;C' "$tmp/marks"
