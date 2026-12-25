# rust-only
# settings: shortcuts_enabled=1
# settings: panel_collapsed=1
# settings: panel_x=1700
# settings: panel_y=1450
# copy: tests/scenarios/anki_tray_fixture/cache anki
# copy: tests/scenarios/anki_tray_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_tray/anki-fake GRIMOIRE_ANKI_MEDIA_DIR=tests/fixtures/anki/media TZ=UTC
# Anki review's Mistakes tray (fork: Anki, anki_tray.rs and editor/anki.rs): a card is kept ONLY when the page holds
# highlighter ink as it is answered (pen ink alone keeps nothing, whatever the rating). The fake helper's serve replies
# (anki_tray_fixture/fake/serve-next-N.json): next (card 1), answer, next (card 2), answer, next (card 3), answer,
# next (card 4, which Undo takes back from), undo (card 3), next (card 3 again), answer, next (none).
# Steps: card 1 with a pen stroke, Again: the tray stays at 0. Card 2 with a highlighter stroke, Good: Tray 1. Card 3
# highlighted and answered Easy: Tray 2; Undo takes the answer back and the snapshot with it: Tray 1; card 3 again, highlighted,
# Hard: Tray 2. The tray sheet lists the two cards (thumbnails come from the picture worker), a tap shows one full size with its
# strokes, Save as notebook makes "Anki mistakes <deck> YYYY-MM-DD", Clear tray asks once and empties it. Done card: Back to decks reopens
# the Anki deck list. `editor.anki.tray` is the count; `editor.anki.tray.view|items|thumbs|full|saving|page` are the sheet's;
# points: `tap panel anki.tray`, `anki.tray.item.1`, `anki.tray.clear|save|close|back|confirm|cancel|prev|next`.
wait 300
tap library app.anki
waitfor library.anki.screen is decks
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
expect editor.anki.tray is 0
# card 1: pen ink only, answered Again: nothing is kept
pen line 300 1400 1400 1460 12 0.6 0.6
wait 300
expect editor.strokes is 1
tap panel anki.show
waitfor editor.anki.paper is back
tap panel anki.again
waitfor editor.anki.card is 2
waitfor editor.anki.paper is front
expect editor.anki.answers is 1
expect editor.strokes is 0
wait 500
expect editor.anki.tray is 0
# card 2: a pen stroke and a highlighter stroke, Good: kept
pen line 300 1380 1400 1420 12 0.6 0.6
tool highlighter
expect editor.tool is highlighter
pen line 250 330 1200 340 14 0.6 0.6
wait 300
expect editor.strokes is 2
tap panel anki.show
waitfor editor.anki.paper is back
tap panel anki.good
waitfor editor.anki.card is 3
waitfor editor.anki.tray is 1
waitfor editor.anki.paper is front
expect editor.strokes is 0
# card 3: highlighted, Easy: kept, then Undo takes the snapshot back with the answer
pen line 250 300 1100 310 14 0.6 0.6
wait 300
tap panel anki.show
waitfor editor.anki.paper is back
tap panel anki.easy
waitfor editor.anki.tray is 2
waitfor editor.anki.card is 4
tap panel anki.undo
waitfor editor.anki.tray is 1
waitfor editor.anki.card is 3
waitfor editor.anki.paper is front
expect editor.anki.answers is 1,3,4
# card 3 again: highlighted, Hard
pen line 250 300 1100 310 14 0.6 0.6
wait 300
tap panel anki.show
waitfor editor.anki.paper is back
tap panel anki.hard
waitfor editor.anki.tray is 2
waitfor editor.anki.side is done
expect editor.anki.answers is 1,3,4,2
waitfor editor.anki.paper is done
shot done
# the tray sheet
tap panel anki.tray
waitfor editor.anki.tray.loaded is 1
expect editor.anki.tray.view is list
expect editor.anki.tray.items is 2
waitfor editor.anki.tray.thumbs is 2
shot tray
# one card full size, with the strokes written on it
tap panel anki.tray.item.1
expect editor.anki.tray.view is item
waitfor editor.anki.tray.full is 1
shot item
tap panel anki.tray.back
expect editor.anki.tray.view is list
# Save as notebook: a toast with the notebook's name, the tray keeps its cards
tap panel anki.tray.save
waitfor toast has Saved as Anki mistakes Pashto · Words
expect editor.anki.tray is 2
# Clear tray asks once; Keep leaves the cards, Clear takes them out
tap panel anki.tray.clear
expect editor.anki.tray.view is confirm
shot confirm
tap panel anki.tray.cancel
expect editor.anki.tray.view is list
expect editor.anki.tray is 2
tap panel anki.tray.clear
tap panel anki.tray.confirm
expect editor.anki.tray.view is list
expect editor.anki.tray.items is 0
expect editor.anki.tray is 0
shot empty
tap panel anki.tray.close
expect editor.anki.tray.view is list
expect editor.anki.tray is 0
# Back to decks reopens the Anki deck list (not the Library's Home)
tap panel anki.back
expect screen is library
expect library.sheet is anki
waitfor library.anki.screen is decks
shot decks
# the saved notebook has a cover of its first page (card and ink) though nobody opened it
tap library anki.close
wait 800
tap library folder.Anki
wait 800
shot covers
wait 1500
quit
