# zookeepr shell integration for zsh (OSC 7 cwd, OSC 133 prompt marks).
# zookeepr starts zsh with ZDOTDIR pointing here, the user's own in ZOOKEEPR_USER_ZDOTDIR (empty when there was
# none). This file is the first one zsh reads: it hands ZDOTDIR back, runs the user's .zshenv, and adds the hooks.

if [[ -n $ZOOKEEPR_USER_ZDOTDIR ]]; then
    ZDOTDIR=$ZOOKEEPR_USER_ZDOTDIR
else
    unset ZDOTDIR
fi
unset ZOOKEEPR_USER_ZDOTDIR

if [[ -o interactive ]]; then
    [[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && source "${ZDOTDIR:-$HOME}/.zshenv"

    typeset -g __zk_ran=
    typeset -g __zk_started=
    typeset -g __zk_pwd=
    typeset -g __zk_cwd_url=

    # Percent-encodes $1 (bytewise) into REPLY.
    __zk_urlencode() {
        local LC_ALL=C c i
        REPLY=
        for ((i = 1; i <= ${#1}; i++)); do
            c=${1[i]}
            # No `printf`: a subshell for each byte is slow, and `-v` came with zsh 5.3.
            [[ $c == [a-zA-Z0-9/._~-] ]] || c=%${(l:2::0:)$(([##16] #c & 255))}
            REPLY+=$c
        done
    }

    # The cwd (OSC 7).
    __zk_report_cwd() {
        if [[ $PWD != $__zk_pwd ]]; then
            local REPLY
            __zk_pwd=$PWD
            __zk_urlencode "$PWD"
            __zk_cwd_url=$REPLY
        fi
        printf '\e]7;file://%s%s\a' "$HOST" "$__zk_cwd_url"
    }

    # First of the precmd hooks: the previous command's end (D), the cwd. zsh keeps $? across hooks, so a user
    # `precmd` function that runs before this one does not change it.
    __zk_precmd() {
        local code=$?
        if [[ -n $__zk_ran ]]; then
            printf '\e]133;D;%s\a' "$code"
        else
            # Behind a line that was thrown away, what the user's hooks print is no typed text.
            printf '\e]133;P;k=s\a'
        fi
        __zk_ran=
        __zk_report_cwd
        return $code
    }

    # Last of the precmd hooks: marks the prompt (A before, B after) around whatever PROMPT the hooks before left. Its
    # start is printed as well: powerlevel10k replaces the prompt afterwards, and so does a hook the user's files added
    # after this one in the first round, whose hooks zsh runs as the list stood when it began.
    __zk_prompt_marks() {
        local code=$?
        printf '\e]133;A\a'
        if [[ $PS1 != $'%{\e]133;A\a%}'* ]]; then
            PS1=$'%{\e]133;A\a%}'$PS1$'%{\e]133;B\a%}'
        fi
        # A right prompt is not typed text. The end of a command makes it output and leaves the row the mark it has: it may be
        # the last of several, which only whoever draws the prompt knows. zookeepr knows this code and ends no command.
        if [[ -n $RPROMPT && $RPROMPT != $'%{\e]133;D;-133\a%}'* ]]; then
            RPROMPT=$'%{\e]133;D;-133\a%}'$RPROMPT$'%{\e]133;B\a%}'
        fi
        return $code
    }

    __zk_preexec() {
        __zk_ran=1
        # What was typed, as it was: a theme may draw the prompt anew, so the screen does not tell. A notice shows its begin;
        # a mark of over 2048 bytes would not be heard at all, and a character takes up to 12.
        local REPLY
        __zk_urlencode "${1[1,160]}"
        printf '\e]133;C;cmdline_url=%s\a' "$REPLY"
    }

    __zk_chpwd() {
        __zk_report_cwd
    }

    # Tab behind `zookeepr`: the words come from the program itself, and where it has none zsh offers files. The first is
    # for the completion system of `compinit`, the second for a zsh without it.
    __zk_complete() {
        local -a offers
        offers=(${(f)"$(command zookeepr core complete "=$PREFIX" "${(@)words[2,CURRENT-1]}" 2>/dev/null)"})
        if (( $#offers )); then
            offers=(${${offers//:/\\:}//$'\t'/:})
            _describe zookeepr offers
        else
            _files
        fi
    }
    __zk_compctl() {
        local -a line
        local at
        read -cA line
        read -cn at
        reply=(${${(f)"$(command zookeepr core complete "=$1" "${(@)line[2,at-1]}" 2>/dev/null)"}%%$'\t'*})
    }

    # Runs once, at the first prompt (after every startup file): the terminal's own CLI first in PATH, and the
    # hooks in their place, the first before and the last after hooks the user's files added.
    __zk_first_precmd() {
        if [[ -n $ZOOKEEPR_BIN_DIR && ${path[1]} != $ZOOKEEPR_BIN_DIR ]]; then
            path=($ZOOKEEPR_BIN_DIR $path)
        fi
        precmd_functions=(__zk_precmd ${precmd_functions:#(__zk_precmd|__zk_prompt_marks|__zk_first_precmd)} __zk_prompt_marks)
        if (( $+functions[compdef] )); then
            (( $+_comps[zookeepr] )) || compdef __zk_complete zookeepr
        else
            compctl -K __zk_compctl + -f zookeepr
        fi
        __zk_report_cwd
        __zk_prompt_marks
    }

    autoload -Uz add-zsh-hook
    add-zsh-hook precmd __zk_first_precmd
    add-zsh-hook preexec __zk_preexec
    add-zsh-hook chpwd __zk_chpwd
fi
