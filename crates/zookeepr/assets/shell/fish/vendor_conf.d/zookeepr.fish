# zookeepr shell integration for fish >= 3.1 (OSC 7 cwd, OSC 133 prompt marks).
# fish reads this from the vendor_conf.d of every XDG_DATA_DIRS entry; zookeepr puts the directory above this
# one first. It runs before the user's config.fish, so everything that needs the user's prompt waits for the
# first prompt.
#
# fish 4.0 marks the prompt itself: OSC 7 and OSC 133 A, C and D (4.0 and later), and B (4.3 and later). What
# fish already sends is not sent twice.

if status is-interactive; and not set -q __zk_integrated
    set -g __zk_integrated 1
    set -g __zk_right r

    set -l __zk_v (string match -r -- '^(\d+)\.(\d+)' $version)
    set -g __zk_own_marks 1
    set -g __zk_own_b 1
    if test (count $__zk_v) -ge 3
        if test $__zk_v[2] -ge 4
            set -e __zk_own_marks
        end
        if test $__zk_v[2] -gt 4; or begin; test $__zk_v[2] -eq 4; and test $__zk_v[3] -ge 3; end
            set -e __zk_own_b
        end
    end

    function __zk_report_cwd
        printf '\e]7;file://%s%s\a' $hostname (string escape --style=url -- $PWD)
    end

    # The terminal's own CLI first in PATH (config.fish may have reset it), the prompt wrapped once, and the cwd.
    function __zk_first_prompt --on-event fish_prompt
        functions -e __zk_first_prompt
        if test -n "$ZOOKEEPR_BIN_DIR"; and test "$PATH[1]" != "$ZOOKEEPR_BIN_DIR"
            set -gx PATH $ZOOKEEPR_BIN_DIR $PATH
        end
        if functions -q fish_prompt; and begin; set -q __zk_own_marks; or set -q __zk_own_b; or functions -q fish_right_prompt; end
            functions -c fish_prompt __zk_user_fish_prompt
            function fish_prompt
                set -l last_status $status
                if set -q __zk_own_marks
                    printf '\e]133;A\a'
                end
                # The user's prompt sees the status of the last command.
                __zk_status $last_status
                set -l shown (__zk_user_fish_prompt $argv | string collect --no-trim-newlines)
                set -g __zk_right r
                if string match -q "*"\n"*" -- "$shown"
                    set -g __zk_right c
                end
                printf "%s" "$shown"
                if set -q __zk_own_b
                    printf '\e]133;B\a'
                end
            end
        end
        # A right prompt is part of the prompt, not of what is typed at it. Behind a prompt of several rows it goes on with the
        # one above: marked as a prompt of its own it would cut off the rows before the last.
        if functions -q fish_right_prompt
            functions -c fish_right_prompt __zk_user_fish_right_prompt
            function fish_right_prompt
                set -l last_status $status
                printf '\e]133;P;k=%s\a' $__zk_right
                __zk_status $last_status
                __zk_user_fish_right_prompt $argv
                printf '\e]133;B\a'
            end
        end
    end

    # Tab behind `zookeepr`: the words come from the program itself, and where it has none fish offers files.
    function __zk_complete
        set -l typed (commandline -ct)
        set -l words (commandline -opc)
        set -l offers (command zookeepr core complete "=$typed" $words[2..-1] 2>/dev/null)
        if set -q offers[1]
            printf '%s\n' $offers
        else
            __fish_complete_path $typed
        end
    end
    complete -c zookeepr -f -a '(__zk_complete)'

    function __zk_status
        return $argv[1]
    end

    if set -q __zk_own_marks
        function __zk_prompt --on-event fish_prompt
            __zk_report_cwd
        end

        function __zk_pwd --on-variable PWD
            __zk_report_cwd
        end

        function __zk_preexec --on-event fish_preexec
            printf '\e]133;C\a'
        end

        function __zk_postexec --on-event fish_postexec
            printf '\e]133;D;%s\a' $status
        end
    end
end
