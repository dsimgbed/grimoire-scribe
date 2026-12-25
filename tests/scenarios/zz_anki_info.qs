# rust-only
# settings: shortcuts_enabled=1
# settings: panel_collapsed=1
# settings: panel_x=1700
# settings: panel_y=1450
# copy: tests/scenarios/anki_info_fixture/cache anki
# copy: tests/scenarios/anki_info_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_info/anki-fake GRIMOIRE_ANKI_MEDIA_DIR=tests/fixtures/anki/media TZ=UTC
# Anki review's Info button and read-only paged Info sheet (fork: Anki, anki_info.rs and editor/anki.rs):
# Card 1 has a long "Background Info" field (headings, list, table, footnote marks, Pashto text);
# card 2 has no info fields ("info": []).
# Probes: editor.anki.info_button (0/1), editor.anki.info (0/1), editor.anki.info.page|pages|title|ready.
# Points: anki.info, anki.info.back|prev|next.
wait 300
tap library app.anki
waitfor library.anki.screen is decks
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
# 1. Front of card 1: Info button is hidden
expect editor.anki.info_button is 0
expect editor.anki.info is 0
# 2. Pen line in the writing area, Show answer: Info button appears
pen line 300 1400 1400 1460 12 0.6 0.6
wait 300
expect editor.strokes is 1
tap panel anki.show
waitfor editor.anki.paper is back
expect editor.anki.info_button is 1
shot answer_with_info
# 3. Open Info sheet
tap panel anki.info
waitfor editor.anki.info.ready is 1
expect editor.anki.info is 1
expect editor.anki.info.title is Background Info
expect editor.anki.info.page is 1
expect editor.anki.info.pages is 2
shot info_p1
# 4. Page next and previous (controls and page-turn actions)
tap panel anki.info.next
expect editor.anki.info.page is 2
waitfor editor.anki.info.ready is 1
shot info_p2
tap panel anki.info.prev
expect editor.anki.info.page is 1
waitfor editor.anki.info.ready is 1
action next-page
expect editor.anki.info.page is 2
waitfor editor.anki.info.ready is 1
action previous-page
expect editor.anki.info.page is 1
waitfor editor.anki.info.ready is 1
# 5. Pen line over the sheet does nothing (Review Focus 2)
pen line 400 900 1200 1100 14 0.6 0.6
wait 300
expect editor.strokes is 1
# 6. Go back closes the Info sheet only, keeping review mode and ink (Review Focus 1)
action go-back
expect editor.anki.info is 0
expect editor.mode is anki
expect editor.strokes is 1
# 7. Reopen Info, close with its Back button
tap panel anki.info
waitfor editor.anki.info.ready is 1
expect editor.anki.info is 1
tap panel anki.info.back
expect editor.anki.info is 0
expect editor.mode is anki
# 8. Grade Good -> card 2 (no info fields), Show answer -> no Info button
tap panel anki.good
waitfor editor.anki.card is 2
waitfor editor.anki.paper is front
expect editor.anki.info_button is 0
tap panel anki.show
waitfor editor.anki.paper is back
expect editor.anki.info_button is 0
tap panel anki.back
expect screen is library
wait 1000
quit
