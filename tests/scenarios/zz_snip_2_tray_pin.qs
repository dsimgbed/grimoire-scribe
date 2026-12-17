# settings: status_mode=1
# settings: mirror_pdf=0
# root: zz_snip_1_capture
# rust-only
# copy: tests/fixtures/stickers-given .
# Snip, phase C: the tray, the pinned card and Go to source, from zz_snip_1's data (a notebook with Snip 1). The tool
# picker's Snips opens the tray on its one tile; a tap on it opens the viewer, whose Pin docks the card at the top of
# the page (its band, full width, takes no ink: a stroke below it is made, one that starts on it is not). A page added
# keeps the card; its Source goes back to page 1. Then, zoomed in and scrolled, two more snips (the second from the
# page's top, with the card moved to the bottom first and back after). From a second notebook, the viewer's Go to
# source opens the first at its page, fitted, with the snipped area on screen below the card; and Snip 3's area, the
# top of the page, which a card on top would cover, has the card move to the bottom (editor.snip.source_rect, the
# area's place on screen). Back returns to the second notebook. (A pen contact leaves the pen near: `pen leave`
# before a finger swipe.)
clock 1700000000
wait 300
tap library card.1
wait 500
expect screen is editor
expect editor.strokes is 2
expect snips.count is 1
pentap panel tool-picker
wait 200
tap panel picker.snips
wait 200
expect editor.modal is snips
waitfor snips.ready is 1
expect snips.names is Snip 1
shot 03-tray
tap panel snips.tile.0
wait 300
expect snips.viewer is 1
shot 04-viewer
tap panel snips.view.pin
wait 400
expect editor.modal is none
expect editor.snip.pinned is Snip 1.png
expect editor.snip.card is 0 72 1860 468
expect editor.snip.card_side is top
shot 05-pinned
# ink below the card; a stroke that starts on the card makes none (its band takes no ink)
pen line 400 1500 1200 1500 30 0.6 0.6
pen leave
wait 200
expect editor.strokes is 3
pen line 500 300 500 800 30 0.6 0.6
pen leave
wait 200
expect editor.strokes is 3
expect editor.snip.pinned is Snip 1.png
# a page turned: the card stays; its Source goes back to page 1
action new-page
wait 400
expect editor.page is 2
expect editor.snip.pinned is Snip 1.png
tap panel snip.card.source
wait 400
expect editor.page is 1
expect editor.view is 1.00 0 0
pinch 930 1400 300 900 6
wait 400
expect editor.view is 2.25 517 778
swipe 2 930 1200 0 -400
wait 300
expect editor.view is 2.25 517 920
pentap panel tool-picker
wait 200
touch down 1323 273
wait 700
touch up 1323 273
wait 200
expect editor.snip.mode is armed
pen down 300 900
pen move 700 1100
pen move 1000 1300
pen up 1000 1300
wait 200
expect editor.snip.mode is boxed
tap panel snip.save
wait 300
expect snips.count is 2
expect editor.snip.last is Snip 2.png
expect editor.snip.last_matches_page is 1
shot 06-zoomed-snip
# a third snip from the top of the page: the card to the bottom (its Bottom button), the view scrolled to the top
tap panel snip.card.side
wait 300
expect editor.snip.card_side is bottom
pen leave
wait 1500
swipe 2 930 1200 0 400
wait 300
expect editor.view is 2.25 517 778
swipe 2 930 1200 0 800
swipe 2 930 1200 0 800
swipe 2 930 1200 0 800
wait 300
expect editor.view is 2.25 517 0
pentap panel tool-picker
wait 200
touch down 1323 273
wait 700
touch up 1323 273
wait 200
pen down 300 200
pen move 700 300
pen move 1000 420
pen up 1000 420
wait 200
expect editor.snip.mode is boxed
tap panel snip.save
wait 300
expect snips.count is 3
expect editor.snip.last is Snip 3.png
tap panel snip.card.side
wait 300
expect editor.snip.card_side is top
# Go to source from another notebook (nb 2, made here, no ink): the tray's viewer opens the source notebook and
# page, as a followed link does (Back returns to nb 2), the page fitted. Snip 2's area shows below the card
pentap panel library
wait 500
expect screen is library
tap library add
tap library add.new-notebook
wait 100
tap library paper.1
wait 100
tap library create
wait 400
expect screen is editor
expect editor.strokes is 0
expect editor.snip.pinned is Snip 1.png
pentap panel tool-picker
wait 200
tap panel picker.snips
wait 200
waitfor snips.ready is 3
expect snips.names is Snip 3|Snip 2|Snip 1
tap panel snips.tile.1
wait 300
expect snips.viewer is 1
tap panel snips.view.source
wait 600
expect editor.modal is none
expect editor.strokes is 3
expect editor.page is 1
expect editor.view is 1.00 0 0
expect editor.snip.source_rect is 650 1320 311 178
expect editor.snip.card_side is top
shot 07-source-visible
# Back: nb 2 again. Snip 3's area is the top of the page, under a card on top: Go to source moves the card to
# the bottom to leave it in view
action go-back
wait 600
expect editor.strokes is 0
pentap panel tool-picker
wait 200
tap panel picker.snips
wait 200
waitfor snips.ready is 3
tap panel snips.tile.0
wait 300
tap panel snips.view.source
wait 600
expect editor.strokes is 3
expect editor.view is 1.00 0 0
expect editor.snip.source_rect is 650 89 311 98
expect editor.snip.card_side is bottom
expect editor.snip.card is 0 2012 1860 468
shot 08-source-card-moved
