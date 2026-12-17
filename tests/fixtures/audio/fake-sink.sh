#!/bin/sh
# A stand-in for the Kindle's player (rust/tests/test_audio.rs): the raw stream it is given goes to a file.
#
#   GRIMOIRE_AUDIO_OUT=<file>          where the stream is written; <file>.pid holds this process's id
#   GRIMOIRE_AUDIO_DIE_AFTER=<n>       take n bytes and then exit (the player dying mid-stream)
#   GRIMOIRE_AUDIO_EXIT_DELAY=<secs>   after the input ends, stay that long before exiting (a slow player)
#
echo $$ > "$GRIMOIRE_AUDIO_OUT.pid"
if [ -n "$GRIMOIRE_AUDIO_DIE_AFTER" ]; then
    exec head -c "$GRIMOIRE_AUDIO_DIE_AFTER" > "$GRIMOIRE_AUDIO_OUT"
fi
if [ -n "$GRIMOIRE_AUDIO_EXIT_DELAY" ]; then
    cat > "$GRIMOIRE_AUDIO_OUT"
    sleep "$GRIMOIRE_AUDIO_EXIT_DELAY"
    exit 0
fi
exec cat > "$GRIMOIRE_AUDIO_OUT"
