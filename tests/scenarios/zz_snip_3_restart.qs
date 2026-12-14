# settings: status_mode=1
# settings: mirror_pdf=0
# root: zz_snip_2_tray_pin
# rust-only
# copy: tests/fixtures/stickers-given .
# Snip, phase C: the pin outlives the app. zz_snip_2 left Snip 1 pinned at the top (snip-pinned.txt: its file, then the
# side) and Snip 3 having moved the card to the bottom to leave its source in view; this start, from a copy of that
# data, opens the notebook again and the card is there, on that side, with its picture drawn: nothing was pinned
# again, so it was read back from the file.
clock 1700000000
wait 300
tap library card.1
wait 600
expect screen is editor
expect editor.snip.pinned is Snip 1.png
expect editor.snip.card_side is bottom
expect editor.snip.card is 0 2012 1860 468
expect snips.count is 3
shot 09-restart
