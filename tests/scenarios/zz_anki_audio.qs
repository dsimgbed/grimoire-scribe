# rust-only
# settings: shortcuts_enabled=1
# settings: panel_collapsed=1
# settings: panel_x=1700
# settings: panel_y=1450
# copy: tests/scenarios/anki_audio_fixture/cache anki
# copy: tests/scenarios/anki_audio_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_audio/anki-fake GRIMOIRE_ANKI_MEDIA_DIR=tests/fixtures/anki/media TZ=UTC GRIMOIRE_AUDIO_SINK=tests/fixtures/audio/fake-sink.sh GRIMOIRE_AUDIO_OUT=build/scen/zz_anki_audio/sink.out GRIMOIRE_AUDIO_HEADPHONES=1
# Anki review plays a card's sounds (editor/anki.rs, anki_audio.rs, audio.rs), here into a fake player that writes
# what it is fed to a file. The fake helper's four cards (anki_audio_fixture/fake, deck options in each):
#  1. front sound word1, answer sound word2, autoplay on, the question replays with the answer (on Play only: like Anki,
#     Show answer plays the answer's own sounds)
#  2. front sounds gone.mp3 (not in the media folder: skipped quietly) and word2
#  3. a deck with autoplay off, front word1, answer word2
#  4. a front with no text, only a sound: a centred Play hint on the card
# `editor.anki.audio` is off, armed (the stream is open), playing:<tag> or paused; audio_plays counts sounds asked for,
# audio_last their files, audio_stops the sounds a stop or a grade cut, audio_toasts the toasts about audio, audio_hint
# the audio-only hint. The first sound of a session waits out the stream's 3 s warm-up, so waits here are generous.
wait 300
tap library app.anki
waitfor library.anki.screen is decks
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
# 1. the front plays by itself; Play is in the header
waitfor editor.anki.audio has playing:
expect editor.anki.audio_plays is 1
expect editor.anki.audio_last is word1.mp3
expect editor.anki.audio_hint is 0
expect editor.at.anki.play not none
expect editor.at.anki.hint is
shot header_play
waitfor editor.anki.audio is armed
shot header_idle
# Play replays; a tap on it while it plays stops it
tap panel anki.play
expect editor.anki.audio has playing:
expect editor.anki.audio_plays is 2
tap panel anki.play
expect editor.anki.audio is armed
expect editor.anki.audio_plays is 2
expect editor.anki.audio_stops is 1
# Show answer: the answer's own sound only (Anki replays the question with it only on Play)
tap panel anki.show
waitfor editor.anki.paper is back
expect editor.anki.audio has playing:
expect editor.anki.audio_plays is 3
expect editor.anki.audio_last is word2.mp3
# grading while it plays cuts it, and the next card's sound plays after it
tap panel anki.good
expect editor.anki.audio_stops is 2
waitfor editor.anki.card is 2
waitfor editor.anki.audio_plays is 4
expect editor.anki.audio_last is gone.mp3,word2.mp3
# 2. a file the media sync has not brought: skipped, the other sound plays, no toast, not paused
waitfor editor.anki.audio is armed
expect editor.anki.audio_toasts is 0
expect toast is
# an answer with no sound of its own plays nothing (the front's does not come back by itself)
tap panel anki.show
waitfor editor.anki.paper is back
wait 500
expect editor.anki.audio_plays is 4
expect editor.anki.audio is armed
expect editor.anki.audio_toasts is 0
tap panel anki.good
waitfor editor.anki.card is 3
# 3. autoplay off: nothing plays by itself, neither the front nor the answer; Play does, on the answer with the question
wait 1500
expect editor.anki.audio_plays is 4
expect editor.anki.audio is armed
tap panel anki.play
expect editor.anki.audio_plays is 5
expect editor.anki.audio_last is word1.mp3
tap panel anki.show
waitfor editor.anki.paper is back
wait 500
expect editor.anki.audio_plays is 5
tap panel anki.play
expect editor.anki.audio_plays is 6
expect editor.anki.audio_last is word1.mp3,word2.mp3
expect editor.anki.audio_hint is 0
tap panel anki.good
waitfor editor.anki.card is 4
# 4. a front that is only a sound shows a Play hint on the card; it plays on a tap too
waitfor editor.anki.paper is front
expect editor.anki.audio_hint is 1
expect editor.at.anki.hint not none
waitfor editor.anki.audio_plays is 7
waitfor editor.anki.audio is armed
shot audio_only
tap panel anki.hint
expect editor.anki.audio has playing:
expect editor.anki.audio_plays is 8
# Show answer silences the front's sound even though the answer has none to play
tap panel anki.show
waitfor editor.anki.paper is back
expect editor.anki.audio is armed
expect editor.anki.audio_plays is 8
expect editor.anki.audio_hint is 0
expect editor.at.anki.hint is
# leaving ends the session's audio (the screen goes back to the library without an error). That the stream is closed
# and the player reaped is checked by the unit tests: test_anki_review front_plays_and_end_leaves_no_player and
# test_audio disarm_closes_and_reaps / drop_closes_and_reaps (the review's keys are gone with the session, so a
# scenario has nothing to expect on)
tap panel anki.back
waitfor screen is library
wait 3000
quit
