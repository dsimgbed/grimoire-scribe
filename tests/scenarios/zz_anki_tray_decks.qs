# rust-only
# settings: shortcuts_enabled=1
# settings: panel_collapsed=1
# settings: panel_x=1700
# settings: panel_y=1450
# copy: tests/scenarios/anki_tray_decks_fixture/cache anki
# copy: tests/scenarios/anki_tray_decks_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_tray_decks/anki-fake GRIMOIRE_ANKI_MEDIA_DIR=tests/fixtures/anki/media TZ=UTC
# Per-deck Mistakes tray scoping in Anki review (fork: Anki, anki_decks.rs, anki_tray.rs, editor/anki.rs):
# Decks are Default (1), Pashto (2), Pashto::Words (3), Cram (4, filtered); served card 1 has "deck": "Pashto::Words".
# 1. Open Pashto::Words, highlight card 1, Good -> waitfor editor.anki.tray is 1.
# 2. Back to decks, open Default -> expect editor.anki.tray is 0; open the tray -> expect editor.anki.tray.items is 0.
# 3. Back to decks, open Pashto -> expect editor.anki.tray is 1 (subdeck item shows in the parent).
# 4. Back to decks, open Cram (filtered) -> expect editor.anki.tray is 1 (filtered deck shows every deck's items).
wait 300
tap library app.anki
waitfor library.anki.screen is decks
# 1. Open Pashto::Words, highlight card 1, Good -> tray count becomes 1
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
expect editor.anki.tray is 0
tool highlighter
expect editor.tool is highlighter
pen line 250 330 1200 340 14 0.6 0.6
wait 300
expect editor.strokes is 1
tap panel anki.show
waitfor editor.anki.paper is back
tap panel anki.good
waitfor editor.anki.card is 2
waitfor editor.anki.tray is 1
# 2. Back to decks, open Default -> tray count is 0 and tray sheet has 0 items
tap panel anki.back
waitfor screen is library
waitfor library.anki.screen is decks
tap library anki.deck.1
waitfor editor.mode is anki
waitfor editor.anki.paper is front
expect editor.anki.tray is 0
tap panel anki.tray
waitfor editor.anki.tray.loaded is 1
expect editor.anki.tray.items is 0
tap panel anki.tray.close
# 3. Back to decks, open Pashto -> tray count is 1 (subdeck item shows in parent)
tap panel anki.back
waitfor screen is library
waitfor library.anki.screen is decks
tap library anki.deck.2
waitfor editor.mode is anki
waitfor editor.anki.paper is front
expect editor.anki.tray is 1
tap panel anki.tray
waitfor editor.anki.tray.loaded is 1
expect editor.anki.tray.items is 1
tap panel anki.tray.close
# 4. Back to decks, open Cram (filtered) -> tray count is 1 and tray sheet has 1 item (filtered shows every deck's items)
tap panel anki.back
waitfor screen is library
waitfor library.anki.screen is decks
tap library anki.deck.4
waitfor editor.mode is anki
waitfor editor.anki.paper is front
expect editor.anki.tray is 1
tap panel anki.tray
waitfor editor.anki.tray.loaded is 1
expect editor.anki.tray.items is 1
tap panel anki.tray.close
tap panel anki.back
waitfor screen is library
wait 500
quit
