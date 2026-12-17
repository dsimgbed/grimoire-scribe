# rust-only
# settings: shortcuts_enabled=1
# settings: panel_collapsed=1
# settings: panel_x=1700
# settings: panel_y=1450
# copy: tests/scenarios/anki_review_fixture/cache anki
# copy: tests/scenarios/anki_review_fixture/fake anki-fake
# copy: tests/scenarios/anki_back_fixture .
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_back/anki-fake GRIMOIRE_ANKI_MEDIA_DIR=tests/fixtures/anki/media TZ=UTC
# Back in Anki review (fork: Anki, editor/anki.rs `anki_shortcut`), as the browser gestures do it. The data root's gestures.ini
# is the owner's: touch.2.left=go-back, touch.2.right=go-forward. In review:
#  - Go back (the gesture, a key's action, the header's Back arrow `anki.back`) ends the session as Back to decks does: the
#    Library, then its Anki deck list. With the Mistakes tray up it closes the tray first (one step).
#  - Go forward and the page-turn and new-page actions do nothing: the "Anki review" notebook keeps its one page and never
#    enters the reading history (`editor.nav_history` stays 0).
#  - The band has Clear, Keep ink, Undo grade and Tray: no Pen, Highlighter or Eraser (`editor.at.anki.pen` is empty).
# The fake helper's serve replies are the review fixture's (each session starts over at serve-next-1).
wait 300
tap library app.anki
waitfor library.anki.screen is decks
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
expect editor.pages is 1
expect editor.nav_history is 0
shot header
# the band's four tools; the pen, highlighter and eraser are the left panel's
expect editor.at.anki.pen is
expect editor.at.anki.hl is
expect editor.at.anki.eraser is
expect editor.at.anki.undo not none
expect editor.at.anki.clear not none
expect editor.at.anki.keep not none
expect editor.at.anki.tray not none
expect editor.at.anki.back not none
# Go forward and the page turns do nothing here; two fingers left (go-back) leaves, two fingers right does nothing
action go-forward
action next-page
action previous-page
action new-page
swipe 2 900 700 400 0
wait 400
expect editor.mode is anki
expect screen is editor
expect editor.pages is 1
expect editor.page is 1
expect editor.nav_history is 0
# Go back as a key's action: the Library, then the Anki deck list
action go-back
waitfor screen is library
waitfor library.anki.screen is decks
expect editor.nav_history is 0
# the gesture: two fingers left
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
swipe 2 1100 700 -400 0
waitfor screen is library
waitfor library.anki.screen is decks
# the header's Back arrow
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
tap panel anki.back
waitfor screen is library
waitfor library.anki.screen is decks
# Back (Esc) leaves the same way
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
action back
waitfor screen is library
waitfor library.anki.screen is decks
# With the tray up, Go back closes the tray first, and the session goes on
tap library anki.deck.3
waitfor editor.mode is anki
waitfor editor.anki.paper is front
tap panel anki.tray
waitfor editor.anki.tray.loaded is 1
expect editor.at.anki.tray.close not none
action go-back
expect editor.at.anki.tray.close is
expect screen is editor
expect editor.mode is anki
expect editor.anki.card is 1
action go-back
waitfor screen is library
waitfor library.anki.screen is decks
expect editor.nav_history is 0
wait 1000
quit
