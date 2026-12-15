# settings: status_mode=1
# settings: mirror_pdf=0
# root: zz_snip_1_capture
# rust-only
# copy: tests/fixtures/stickers-given .
# Snip, phase B: placing a snip onto a page, from zz_snip_1's data (a notebook on ruled paper with Snip 1). On a new
# page, the Snips viewer's Place puts the snip over the page at its own size, in the middle of the screen, with the
# Smaller / Larger / Place / Cancel bar under it. A pen drag moves it (its outline follows, the pixels come back on
# the lift); Larger grows it a step about its middle; Place makes it part of the page's paper: the page goes onto a
# picture (an image paper of the template role, 0x50......, so a page added after it is ruled again) of the ruled lines with the snip on them, and the strokes stay
# strokes (none here). Undo takes the snip off (the ruled paper again), Redo puts it back; ink written over it is
# a stroke as on any page.
clock 1700000000
wait 300
tap library card.1
wait 500
expect screen is editor
expect editor.strokes is 2
action new-page
wait 400
expect editor.page is 2
expect editor.strokes is 0
expect editor.snip.paper is 00000001
pentap panel tool-picker
wait 200
tap panel picker.snips
wait 200
waitfor snips.ready is 1
tap panel snips.tile.0
wait 300
expect snips.viewer is 1
shot 01-viewer-place
tap panel snips.view.place
wait 300
expect editor.modal is snip
expect editor.snip.mode is placing
expect editor.snip.place is 505 1060 850 360
shot 02-placing
pen down 930 1240
pen move 900 1000
pen move 800 700
pen up 800 700
pen leave
wait 200
expect editor.snip.mode is placing
expect editor.snip.place is 375 520 850 360
tap panel snip.larger
wait 200
expect editor.snip.place is 269 475 1063 450
shot 03-moved-larger
tap panel snip.place
wait 400
expect editor.snip.mode is off
expect editor.modal is none
expect editor.strokes is 0
shot 04-placed
action new-page
wait 400
expect editor.page is 3
expect editor.snip.paper is 00000001
action previous-page
wait 400
expect editor.page is 2
action undo
wait 300
expect editor.snip.paper is 00000001
shot 05-undone
action redo
wait 300
expect editor.snip.mode is off
action tool:ballpoint
pen line 300 1800 1500 1800 30 0.6 0.6
pen leave
wait 200
expect editor.strokes is 1
shot 06-ink-over
# Phase A, pick-up: in Snip mode a tap on the placed snip picks it up where it is; moved and placed again, it goes
# onto the ruled paper it was first placed onto (the old spot clean), the ink stays a stroke
action snip
wait 200
expect editor.snip.mode is armed
pen down 600 600
pen up 600 600
pen leave
wait 200
expect editor.snip.mode is placing
expect editor.snip.place is 269 475 1063 450
pen down 600 600
pen move 600 900
pen move 600 1300
pen up 600 1300
pen leave
wait 200
expect editor.snip.place is 269 1175 1063 450
tap panel snip.place
wait 400
expect editor.snip.mode is off
expect editor.strokes is 1
shot 07-picked-up-moved
