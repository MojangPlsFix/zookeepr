# zookeepr shell integration for fish >= 3.1 (OSC 7 cwd, OSC 133 prompt marks).
# fish reads this from the vendor_conf.d of every XDG_DATA_DIRS entry; zookeepr puts the directory above this
# one first. It runs before the user's config.fish, so everything that needs the user's prompt waits for the
# first prompt.
#
# fish 4.0 marks the prompt itself: OSC 7 and OSC 133 A, C and D (4.0 and later), and B (4.3 and later). What
# fish already sends is not sent twice.

if status is-interactive; and not set -q __zk_integrated
    set -g __zk_integrated 1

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
        # What the user's prompts print is taken first of all: they see $status and $pipestatus of the last command.
        if functions -q fish_prompt; and begin; set -q __zk_own_marks; or set -q __zk_own_b; end
            functions -c fish_prompt __zk_user_fish_prompt
            function fish_prompt
                set -l shown (__zk_user_fish_prompt $argv | string collect --no-trim-newlines)
                if set -q __zk_own_marks
                    printf '\e]133;A\a'
                end
                printf '%s' "$shown"
                if set -q __zk_own_b
                    printf '\e]133;B\a'
                end
            end
        end
        # A right prompt is not typed text. The end of a command makes it output and leaves the row the mark it has: it may be
        # the last of several. zookeepr knows this code and ends no command.
        if functions -q fish_right_prompt
            functions -c fish_right_prompt __zk_user_fish_right_prompt
            function fish_right_prompt
                set -l shown (__zk_user_fish_right_prompt $argv | string collect --no-trim-newlines)
                printf '\e]133;D;-133\a%s\e]133;B\a' "$shown"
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

    if set -q __zk_own_marks
        function __zk_prompt --on-event fish_prompt
            __zk_report_cwd
        end

        function __zk_pwd --on-variable PWD
            __zk_report_cwd
        end

        # zookeepr hears none of a mark of over 2048 bytes: the begin of the command is said.
        function __zk_preexec --on-event fish_preexec
            set -l begins (string sub -l 160 -- "$argv" | string collect)
            printf '\e]133;C;cmdline_url=%s\a' (string escape --style=url -- "$begins")
        end

        function __zk_postexec --on-event fish_postexec
            printf '\e]133;D;%s\a' $status
        end
    else
        # fish's own mark has the whole command, and zookeepr hears none of over 2048 bytes: then one with its begin.
        function __zk_preexec --on-event fish_preexec
            if test (string length -- (string escape --style=url -- "$argv")) -gt 1920
                set -l begins (string sub -l 160 -- "$argv" | string collect)
                printf '\e]133;C;cmdline_url=%s\a' (string escape --style=url -- "$begins")
            end
        end
    end
end
