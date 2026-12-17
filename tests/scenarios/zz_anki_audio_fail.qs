# rust-only
# settings: shortcuts_enabled=1
# settings: panel_collapsed=1
# settings: panel_x=1700
# settings: panel_y=1450
# copy: tests/scenarios/anki_audio_short_fixture/cache anki
# copy: tests/scenarios/anki_audio_short_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_audio_fail/anki-fake GRIMOIRE_ANKI_MEDIA_DIR=tests/fixtures/anki/media TZ=UTC GRIMOIRE_AUDIO_SINK=tests/fixtures/audio/fake-sink.sh GRIMOIRE_AUDIO_OUT=build/scen/zz_anki_audio_fail/sink.out GRIMOIRE_AUDIO_HEADPHONES=1 GRIMOIRE_AUDIO_DIE_AFTER=100000
# The Kindle's player dies after a moment (its Bluetooth is in trouble): one toast, audio is paused for the session (no
# sound by itself on the next card, no reopening), and a tap on Play tries exactly once more.
wait 300
tap library app.anki
waitfor library.anki.screen is decks
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
waitfor editor.anki.audio is paused
expect editor.anki.audio_toasts is 1
expect toast has stopped working
expect editor.anki.audio_plays is 1
expect editor.at.anki.play not none
tap panel anki.show
waitfor editor.anki.paper is back
tap panel anki.good
waitfor editor.anki.card is 2
waitfor editor.anki.paper is front
wait 1500
expect editor.anki.audio is paused
expect editor.anki.audio_plays is 1
expect editor.anki.audio_toasts is 1
# a tap on Play tries once; the player dies again
tap panel anki.play
waitfor editor.anki.audio_plays is 2
waitfor editor.anki.audio is paused
wait 1500
expect editor.anki.audio_plays is 2
expect editor.anki.audio_toasts is 2
tap panel anki.back
waitfor screen is library
wait 500
quit
