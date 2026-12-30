status is-interactive; or return
function __vesper_prompt --on-event fish_prompt
    set -l path_uri (string replace -a '%' '%25' -- "$PWD" | string replace -a \e '%1B' | string replace -a \a '%07')
    printf '\e]7;file://%s%s\a\e]133;A\a' "$hostname" "$path_uri"
end
function __vesper_start --on-event fish_preexec
    printf '\e]133;B\a\e]133;C\a'
end
function __vesper_done --on-event fish_postexec
    printf '\e]133;D;%d\a' $status
end
# Servers rarely know this terminal by name; vesper-ssh offers to teach them.
if test "$TERM" = vesper
    function ssh --wraps ssh
        TERM=xterm-256color command ssh $argv
    end
end
