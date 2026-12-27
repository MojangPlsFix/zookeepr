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

    # The cwd (OSC 7), percent-encoded bytewise.
    __zk_report_cwd() {
        if [[ $PWD != $__zk_pwd ]]; then
            __zk_pwd=$PWD
            local LC_ALL=C bytes=$PWD out= c i
            for ((i = 1; i <= ${#bytes}; i++)); do
                c=${bytes[i]}
                case $c in
                    [a-zA-Z0-9/._~-]) out+=$c ;;
                    *) out+=$(printf '%%%02X' "'$c") ;;
                esac
            done
            __zk_cwd_url=$out
        fi
        printf '\e]7;file://%s%s\a' "$HOST" "$__zk_cwd_url"
    }

    # First of the precmd hooks: the previous command's end (D), the cwd. zsh keeps $? across hooks, so a user
    # `precmd` function that runs before this one does not change it.
    __zk_precmd() {
        local code=$?
        if [[ -n $__zk_ran ]]; then
            printf '\e]133;D;%s\a' "$code"
        fi
        __zk_ran=
        __zk_report_cwd
        return $code
    }

    # Last of the precmd hooks: marks the prompt (A before, B after) around whatever PROMPT the hooks before left.
    __zk_prompt_marks() {
        local code=$?
        if [[ $PS1 != $'%{\e]133;A\a%}'* ]]; then
            PS1=$'%{\e]133;A\a%}'$PS1$'%{\e]133;B\a%}'
        fi
        # A right prompt is part of the prompt, not of what is typed at it.
        if [[ -n $RPROMPT && $RPROMPT != $'%{\e]133;P;k=r\a%}'* ]]; then
            RPROMPT=$'%{\e]133;P;k=r\a%}'$RPROMPT$'%{\e]133;B\a%}'
        fi
        return $code
    }

    __zk_preexec() {
        __zk_ran=1
        printf '\e]133;C\a'
    }

    __zk_chpwd() {
        __zk_report_cwd
    }

    # Runs once, at the first prompt (after every startup file): the terminal's own CLI first in PATH, and the
    # hooks in their place, the first before and the last after hooks the user's files added. zsh runs this round's
    # hooks as the list stood when it began, so a hook the user's files added after this one (a theme such as Oh My
    # Posh setting PS1) still runs after the marks went into PS1 and may replace them: the first prompt's start is
    # printed here as well, or a program that ends before it (a resumed agent) would never see its prompt return.
    __zk_first_precmd() {
        if [[ -n $ZOOKEEPR_BIN_DIR && ${path[1]} != $ZOOKEEPR_BIN_DIR ]]; then
            path=($ZOOKEEPR_BIN_DIR $path)
        fi
        precmd_functions=(__zk_precmd ${precmd_functions:#(__zk_precmd|__zk_prompt_marks|__zk_first_precmd)} __zk_prompt_marks)
        __zk_report_cwd
        printf '\e]133;A\a'
        __zk_prompt_marks
    }

    autoload -Uz add-zsh-hook
    add-zsh-hook precmd __zk_first_precmd
    add-zsh-hook preexec __zk_preexec
    add-zsh-hook chpwd __zk_chpwd
fi
