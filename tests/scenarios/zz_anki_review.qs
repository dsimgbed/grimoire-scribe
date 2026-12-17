# rust-only
# settings: shortcuts_enabled=1
# settings: panel_collapsed=1
# settings: panel_x=1700
# settings: panel_y=1450
# copy: tests/scenarios/anki_review_fixture/cache anki
# copy: tests/scenarios/anki_review_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_review/anki-fake GRIMOIRE_ANKI_MEDIA_DIR=tests/fixtures/anki/media TZ=UTC
# Anki review (fork: Anki, editor/anki.rs): a deck tapped on the deck list opens the "Anki review" notebook in the
# editor. The card is the page's paper (top 40%, painted, never stored in the notebook), the pen writes below it,
# and a control band at the bottom has the tool strip (Clear, Keep ink, Undo grade, Tray) and
# Show answer, then Again, Hard, Good, Easy. The fake helper's serve replies are anki_review_fixture/fake/serve-next-N.json,
# one per request line, in this order: next (the Pashto card), answer, next (the picture card), undo, next (the Pashto
# card again), answer, next, answer, next (the long card), answer, next (none). `editor.anki.*` keys: side (front, back,
# done), card (the number of the card on show), left (new+learning+review of it), paper (what the card area shows),
# keep, answers (the ratings the helper took), ink_in_band (stroke points inside the band), pages, page, tray, band.
wait 300
tap library app.anki
waitfor library.anki.screen is decks
tap library anki.deck.3
waitfor editor.mode is anki
expect screen is editor
expect editor.anki.side is front
expect editor.anki.card is 1
expect editor.anki.left is 35
waitfor editor.anki.paper is front
shot front
# the pen writes an answer in the writing area, below the card
pen line 300 1400 1400 1460 12 0.6 0.6
wait 400
expect editor.strokes is 1
tap panel anki.show
expect editor.anki.side is back
waitfor editor.anki.paper is back
expect editor.strokes is 1
shot back
tap panel anki.good
waitfor editor.anki.card is 2
expect editor.anki.answers is 3
expect editor.strokes is 0
expect editor.anki.side is front
waitfor editor.anki.paper is front
shot picture
# a stroke from the writing area into the band ends above it; the band never takes ink
pen line 900 1500 900 2450 24 0.6 0.6
wait 400
expect editor.strokes is 1
expect editor.anki.ink_in_band is 0
shot cut
# Undo grade takes the grade back and shows card 1's front again, the ink gone
tap panel anki.undo
waitfor editor.anki.card is 1
expect editor.strokes is 0
expect editor.anki.side is front
expect editor.anki.answers is 3
waitfor editor.anki.paper is front
# the band holds no pen, highlighter or eraser button any more (the editor's left panel picks the tool)
expect editor.at.anki.pen is
expect editor.at.anki.hl is
expect editor.at.anki.eraser is
tool highlighter
expect editor.tool is highlighter
tool inkpen
expect editor.tool is inkpen
tap panel anki.show
waitfor editor.anki.paper is back
tap panel anki.good
waitfor editor.anki.card is 2
expect editor.anki.answers is 3,3
# Keep ink: a stroke stays across the next card; off again, Clear takes the page's strokes
expect editor.anki.keep is 0
tap panel anki.keep
expect editor.anki.keep is 1
pen line 300 1600 1400 1640 12 0.6 0.6
wait 400
expect editor.strokes is 1
tap panel anki.show
waitfor editor.anki.paper is back
tap panel anki.easy
waitfor editor.anki.card is 3
expect editor.strokes is 1
expect editor.anki.answers is 3,3,4
tap panel anki.keep
expect editor.anki.keep is 0
tap panel anki.clear
expect editor.strokes is 0
# The Tray shows its count (0: no card was highlighted); its sheet opens and Close shuts it (zz_anki_tray has the rest)
expect editor.anki.tray is 0
tap panel anki.tray
waitfor editor.anki.tray.loaded is 1
expect editor.anki.tray.items is 0
tap panel anki.tray.close
expect editor.anki.side is front
# a long answer takes two pages: the arrows page it
tap panel anki.show
waitfor editor.anki.paper is back
expect editor.anki.pages is 2
expect editor.anki.page is 1
tap panel anki.next
waitfor editor.anki.paper is back
expect editor.anki.page is 2
shot page2
tap panel anki.prev
waitfor editor.anki.paper is back
expect editor.anki.page is 1
tap panel anki.again
waitfor editor.anki.side is done
expect editor.anki.answers is 3,3,4,1
waitfor editor.anki.paper is done
shot done
tap panel anki.back
expect screen is library
# the session thread quits the helper, then starts the background Sync (calls.log: quit, then sync)
wait 1500
quit
