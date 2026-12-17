# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# copy: tests/fixtures/stickers-given .
# (the stickers that come with Grimoire given already: the sticker library starts empty)
# Snip, phase C: capture. A new notebook on ruled paper, two strokes written. A hold on Select in the tool picker
# (HOLD_MS) closes the picker and arms Snip mode; a pen drag over the strokes draws the dashed box and, on the lift,
# the Save / Pin / Cancel bar; Save writes the box as a picture in grimoire/snips ("Snip 1.png", PNG with its
# source's metadata) without touching the page (still two strokes), and says so. The picture is of the page alone,
# as drawn now: editor.snip.last_matches_page re-captures the same box and compares it pixel for pixel with the file.
# A drag under 3 mm is a tap in Snip mode: nothing is boxed, the mode stays armed; Back leaves it.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap library paper.1
wait 100
tap library create
wait 400
expect screen is editor
action tool:ballpoint
pen line 350 820 1050 840 40 0.6 0.6
pen leave
pen curve 600 1000 40 60 0.6 3
pen leave
wait 100
expect editor.strokes is 2
expect stickers.count is 0
expect snips.count is 0
expect editor.snip.mode is off
# Snip mode from the tool picker: a hold on Select
pentap panel tool-picker
wait 200
expect editor.modal is tools
expect editor.at.picker.select is 1323 273
touch down 1323 273
wait 700
touch up 1323 273
wait 200
expect editor.modal is snip
expect editor.snip.mode is armed
shot 01-armed
# the box: dragged with the pen over both strokes
pen down 300 760
pen move 700 900
pen move 1150 1120
pen up 1150 1120
wait 200
expect editor.snip.mode is boxed
shot 02-boxed
# Save: the bar's button writes the picture (off the lift, in the tick); the page is as it was
tap panel snip.save
wait 300
expect editor.snip.mode is off
expect snips.count is 1
expect editor.snip.last is Snip 1.png
expect editor.snip.last_matches_page is 1
expect toast is Snip saved
expect editor.strokes is 2
# a drag of 1 mm is a tap: no box, still armed; Back leaves Snip mode
pentap panel tool-picker
wait 200
touch down 1323 273
wait 700
touch up 1323 273
wait 200
expect editor.snip.mode is armed
pen down 400 400
pen move 408 404
pen up 412 408
wait 200
expect editor.snip.mode is armed
expect editor.snip.box is
action back
wait 200
expect editor.snip.mode is off
expect snips.count is 1
expect editor.strokes is 2
