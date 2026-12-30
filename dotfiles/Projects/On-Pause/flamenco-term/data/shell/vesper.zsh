[[ -o interactive && -z ${__vesper_loaded-} ]] || return
typeset -g __vesper_loaded=1
autoload -Uz add-zsh-hook
_vesper_prompt() {
    local result=$? path_uri=${PWD//\%/%25}
    path_uri=${path_uri//$'\e'/%1B}
    path_uri=${path_uri//$'\a'/%07}
    printf '\e]133;D;%d\a\e]7;file://%s%s\a\e]133;A\a' "$result" "$HOST" "$path_uri"
}
_vesper_start() { printf '\e]133;C\a' }
add-zsh-hook precmd _vesper_prompt
add-zsh-hook preexec _vesper_start
PROMPT+=$'%{\e]133;B\a%}'
# Servers rarely know this terminal by name; vesper-ssh offers to teach them.
[[ $TERM == vesper ]] && ssh() { TERM=xterm-256color command ssh "$@"; }
true
