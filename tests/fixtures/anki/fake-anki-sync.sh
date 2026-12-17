#!/bin/sh
# A stand-in for the anki-sync helper (rust/tests/test_anki_sync.rs and the Anki scenarios).
#
#   FAKE_ANKI_DIR=<dir>   where the scripted answers live and where calls.log is written
#
# One-shot commands print <dir>/<command>.json (nothing when it is missing), then exit with the
# number in <command>.exit (default 0). Optional: <command>.stderr is printed on stderr first, and
# <command>.sleep (seconds) is waited out and then nothing is printed (a helper that hangs), and
# <command>.delay (seconds) is waited out before the answer is printed (a slow one).
#
# `serve` reads request lines on stdin and answers each with the next <dir>/serve-next-<n>.json
# (n = 1, 2, ...), after waiting out <dir>/serve-next-<n>.sleep seconds when that file exists. A
# `quit` request ends it, with no answer, as the real helper does. When <dir>/serve.json exists
# `serve` instead prints it and exits (<dir>/serve.exit, default 2): the helper's one-shot style
# refusal for a missing deck or collection.
#
# <dir>/calls.log gets one `ARGV ...` line per run (every argument, as given) and one
# `STDIN ...` line per line read on stdin.
dir=${FAKE_ANKI_DIR:?FAKE_ANKI_DIR is not set}
log=$dir/calls.log
echo "ARGV $*" >> "$log"

cmd=
skip=0
for a in "$@"; do
    if [ "$skip" = 1 ]; then skip=0; continue; fi
    case $a in
        --col-dir|--media-dir) skip=1 ;;
        -*) ;;
        *) cmd=$a; break ;;
    esac
done

if [ "$cmd" = serve ]; then
    if [ -f "$dir/serve.json" ]; then
        cat "$dir/serve.json"
        code=2
        [ -f "$dir/serve.exit" ] && code=$(cat "$dir/serve.exit")
        exit "$code"
    fi
    n=0
    while IFS= read -r line; do
        echo "STDIN $line" >> "$log"
        case $line in
            *'"quit"'*) exit 0 ;;
        esac
        n=$((n + 1))
        [ -f "$dir/serve-next-$n.sleep" ] && sleep "$(cat "$dir/serve-next-$n.sleep")"
        if [ -f "$dir/serve-next-$n.json" ]; then
            cat "$dir/serve-next-$n.json"
        else
            echo '{"ok":false,"error":"other","message":"fake: no scripted reply"}'
        fi
    done
    exit 0
fi

if [ "$cmd" = login ]; then
    while IFS= read -r line; do echo "STDIN $line" >> "$log"; done
fi
[ -f "$dir/$cmd.sleep" ] && exec sleep "$(cat "$dir/$cmd.sleep")"
[ -f "$dir/$cmd.delay" ] && sleep "$(cat "$dir/$cmd.delay")"
[ -f "$dir/$cmd.stderr" ] && cat "$dir/$cmd.stderr" >&2
[ -f "$dir/$cmd.json" ] && cat "$dir/$cmd.json"
code=0
[ -f "$dir/$cmd.exit" ] && code=$(cat "$dir/$cmd.exit")
exit "$code"
