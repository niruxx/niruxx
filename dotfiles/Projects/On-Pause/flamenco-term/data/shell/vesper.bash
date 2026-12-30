# Source in an interactive Bash after setting PS1.
[[ $- == *i* && ! ${__vesper_loaded-} ]] || return
__vesper_loaded=1
__vesper_prompt() {
    local status=$? path=$PWD
    path=${path//%/%25}
    path=${path//$'\e'/%1B}
    path=${path//$'\a'/%07}
    printf '\e]133;D;%d\a\e]7;file://%s%s\a\e]133;A\a' "$status" "$HOSTNAME" "$path"
    return "$status"
}
PROMPT_COMMAND=(__vesper_prompt "${PROMPT_COMMAND[@]}")
PS1+='\[\e]133;B\a\]'
PS0=$'\e]133;C\a'"${PS0-}"
# Servers rarely know this terminal by name; vesper-ssh offers to teach them.
[[ $TERM == vesper ]] && ssh() { TERM=xterm-256color command ssh "$@"; }
true
