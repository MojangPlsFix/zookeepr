# zookeepr shell integration for bash >= 4.4 (OSC 7 cwd, OSC 133 prompt marks).
# Started as `bash --rcfile <this file> -i`; it stands in for the user's startup files and never edits them.

if [ -n "${ZOOKEEPR_SHELL_LOGIN-}" ]; then
    # A login shell reads /etc/profile, then the first of the user's profile files.
    unset ZOOKEEPR_SHELL_LOGIN
    [ -r /etc/profile ] && . /etc/profile
    for __zk_file in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
        if [ -r "$__zk_file" ]; then
            . "$__zk_file"
            break
        fi
    done
    unset __zk_file
else
    [ -r "$HOME/.bashrc" ] && . "$HOME/.bashrc"
fi

# Some profiles reset PATH: the terminal's own CLI stays first.
if [ -n "${ZOOKEEPR_BIN_DIR-}" ]; then
    case ":$PATH:" in
        ":$ZOOKEEPR_BIN_DIR:"*) ;;
        *) PATH="$ZOOKEEPR_BIN_DIR${PATH:+:$PATH}" ;;
    esac
fi

__zk_ran=
__zk_first=1
__zk_pwd=
__zk_cwd_url=

# Percent-encodes $1 (bytewise) into REPLY.
__zk_urlencode() {
    local LC_ALL=C s=$1 c i
    REPLY=
    for ((i = 0; i < ${#s}; i++)); do
        c=${s:i:1}
        case $c in
            [a-zA-Z0-9/._~-]) REPLY+=$c ;;
            *)
                printf -v c '%%%02X' "'$c"
                REPLY+=$c
                ;;
        esac
    done
}

# First prompt command: the previous command's end (D) and the cwd (OSC 7). Reads $? before anything else.
__zk_precmd() {
    local code=$?
    if [ -n "$__zk_ran" ]; then
        printf '\e]133;D;%s\a' "$code"
    else
        # Behind a line that was thrown away, what the user's hooks print is no typed text.
        printf '\e]133;P;k=s\a'
    fi
    __zk_ran=
    if [ "$PWD" != "$__zk_pwd" ]; then
        __zk_pwd=$PWD
        __zk_urlencode "$PWD"
        __zk_cwd_url=$REPLY
    fi
    printf '\e]7;file://%s%s\a' "$HOSTNAME" "$__zk_cwd_url"
    __zk_first=
    return "$code"
}

# Last prompt command: marks the prompt (A before, B after) around whatever PS1 the user's hooks left.
__zk_prompt_marks() {
    local code=$? eol
    if [[ $PS1 != "$__zk_ps1_start"* ]]; then
        # readline draws only the last line again (a resize, Ctrl+C), without A: marked too, it stays prompt and is
        # not taken for typed input. A prompt a command prints may break inside that command, so it is left as it is.
        if [[ $PS1 != *'$('* && $PS1 != *'`'* ]]; then
            for eol in '\n' $'\n'; do
                [[ $PS1 == *"$eol"* ]] && PS1=${PS1%"$eol"*}$eol$__zk_ps1_last${PS1##*"$eol"}
            done
        fi
        PS1=$__zk_ps1_start$PS1$__zk_ps1_end
    fi
    return "$code"
}

__zk_ps1_start='\[\e]133;A\a\]'
__zk_ps1_last='\[\e]133;P;k=s\a\]'
__zk_ps1_end='\[\e]133;B\a\]'
# C when a command starts running; the expansion also records that one did.
PS0=${PS0-}$'\e]133;C\a''${__zk_ran:$((__zk_ran=1)):0}'

if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    PROMPT_COMMAND=(__zk_precmd "${PROMPT_COMMAND[@]}" __zk_prompt_marks)
else
    PROMPT_COMMAND="__zk_precmd${PROMPT_COMMAND:+$'\n'$PROMPT_COMMAND}"$'\n__zk_prompt_marks'
fi

# Tab behind `zookeepr`: the words come from the program itself; where it has none bash offers files. One of the user stays.
__zk_complete() {
    local word
    COMPREPLY=()
    while IFS=$'\t' read -r word _; do
        COMPREPLY+=("$word")
    done < <(command zookeepr core complete "=${COMP_WORDS[COMP_CWORD]}" "${COMP_WORDS[@]:1:COMP_CWORD-1}" 2>/dev/null)
}
complete -p zookeepr >/dev/null 2>&1 || complete -o default -F __zk_complete zookeepr
