# settings: status_mode=1
# settings: mirror_pdf=0
# root: zz_snip_1_capture
# rust-only
# copy: tests/fixtures/stickers-given .
# The Snips drawer, from zz_snip_1's data (a notebook with two strokes and Snip 1). Two more snips are made; the
# panel's Snips drawer button (under Library) shows the drawer at the side, against the screen edge on the panel's
# side, the snips listed newest first. A stroke beside it inks; one that runs into it is made but ends at its edge;
# one that starts on it makes none. A tap on a snip shows it large (Back / Pin / Source); Pin pins it as the card and
# the drawer stays, under the card. The edge button docks it at the top, the bottom, then the side again. A held snip
# is picked up ("Tap where it goes") and a tap on the first puts it there: the order is saved and the Snips tray
# follows it. The panel button hides the drawer and shows it again as it was. zz_snip_6 starts from this data.
clock 1700000000
wait 300
tap library card.1
wait 500
expect screen is editor
expect editor.strokes is 2
expect snips.count is 1
# two more snips: a hold on Select in the tool picker, a box, Save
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
tap panel snip.save
wait 300
pen leave
wait 1500
pentap panel tool-picker
wait 200
touch down 1323 273
wait 700
touch up 1323 273
wait 200
pen down 200 300
pen move 600 500
pen move 900 700
pen up 900 700
wait 200
tap panel snip.save
wait 300
expect snips.count is 3
pen leave
wait 1500
# the drawer at the side, newest first
tap panel snips-drawer
wait 300
expect editor.snip.drawer_edge is side
expect editor.snip.drawer is 1072 72 788 2408
expect editor.snip.drawer_names is Snip 3|Snip 2|Snip 1
waitfor editor.snip.drawer_ready is 1
shot 01-drawer-side
# beside it, into it, from it
pen line 200 1500 800 1500 30 0.6 0.6
pen leave
wait 200
expect editor.strokes is 3
pen line 700 1700 1500 1700 30 0.6 0.6
pen leave
wait 200
expect editor.strokes is 4
pen line 1500 2000 900 2300 30 0.6 0.6
pen leave
wait 200
expect editor.strokes is 4
shot 02-ink-beside
# one snip large; Pin; back to the list
tap panel snip.drawer.tile.1
wait 300
expect editor.snip.drawer_view is Snip 2.png
shot 03-large
tap panel snip.drawer.pin
wait 400
expect editor.snip.pinned is Snip 2.png
expect editor.snip.drawer is 1072 580 788 1900
tap panel snip.drawer.back
wait 300
expect editor.snip.drawer_view is
shot 04-under-the-card
# the three edges
tap panel snip.drawer.edge
wait 300
expect editor.snip.drawer_edge is top
expect editor.snip.drawer is 0 580 1860 646
shot 05-top
tap panel snip.drawer.edge
wait 300
expect editor.snip.drawer_edge is bottom
expect editor.snip.drawer is 0 1834 1860 646
shot 06-bottom
tap panel snip.drawer.edge
wait 300
expect editor.snip.drawer_edge is side
# Snip 1 (the third) picked up and put first
expect editor.snip.drawer_at.tile.2 is 1388 1641
touch down 1388 1641
wait 800
touch up 1388 1641
wait 200
expect editor.snip.drawer_held is Snip 1.png
shot 07-held
tap panel snip.drawer.tile.0
wait 300
expect editor.snip.drawer_held is
expect editor.snip.drawer_names is Snip 1|Snip 3|Snip 2
# hidden and shown again, as it was
tap panel snips-drawer
wait 300
expect editor.snip.drawer is
tap panel snips-drawer
wait 300
expect editor.snip.drawer_edge is side
expect editor.snip.drawer_names is Snip 1|Snip 3|Snip 2
# the tray in the same order
pentap panel tool-picker
wait 200
tap panel picker.snips
wait 200
waitfor snips.ready is 3
expect snips.names is Snip 1|Snip 3|Snip 2
