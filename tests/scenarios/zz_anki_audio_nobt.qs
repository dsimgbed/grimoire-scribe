# rust-only
# settings: shortcuts_enabled=1
# settings: panel_collapsed=1
# settings: panel_x=1700
# settings: panel_y=1450
# copy: tests/scenarios/anki_audio_short_fixture/cache anki
# copy: tests/scenarios/anki_audio_short_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_audio_nobt/anki-fake GRIMOIRE_ANKI_MEDIA_DIR=tests/fixtures/anki/media TZ=UTC GRIMOIRE_AUDIO_SINK=tests/fixtures/audio/fake-sink.sh GRIMOIRE_AUDIO_OUT=build/scen/zz_anki_audio_nobt/sink.out GRIMOIRE_AUDIO_HEADPHONES=0
# No earbuds connected (the Kindle's Bluetooth manager names none): the first card's sound opens no stream, one toast
# tells the owner where to connect them, and it is not repeated on the next card or on a tap of Play, which stays.
wait 300
tap library app.anki
waitfor library.anki.screen is decks
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
waitfor editor.anki.audio_toasts is 1
expect toast has headphones
expect editor.anki.audio is off
expect editor.anki.audio_plays is 0
expect editor.at.anki.play not none
shot no_headphones
tap panel anki.show
waitfor editor.anki.paper is back
tap panel anki.good
waitfor editor.anki.card is 2
waitfor editor.anki.paper is front
wait 1500
expect editor.anki.audio_toasts is 1
expect editor.anki.audio is off
expect editor.anki.audio_plays is 0
tap panel anki.play
wait 1500
expect editor.anki.audio_toasts is 1
expect editor.anki.audio is off
expect editor.anki.audio_plays is 0
tap panel anki.back
waitfor screen is library
wait 500
quit
