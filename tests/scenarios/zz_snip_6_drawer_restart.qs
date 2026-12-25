# settings: status_mode=1
# settings: mirror_pdf=0
# root: zz_snip_5_drawer
# rust-only
# copy: tests/fixtures/stickers-given .
# The Snips drawer outlives the app: zz_snip_5 left it open at the side with the owner's order (Snip 1 first) and
# Snip 2 pinned; this start, from a copy of that data, opens the notebook again and the drawer is there as it was,
# read back from snip-drawer.txt and snip-order.txt, under the card.
clock 1700000000
wait 300
tap library card.1
wait 600
expect screen is editor
expect editor.snip.pinned is Snip 2.png
expect editor.snip.drawer_edge is side
expect editor.snip.drawer is 1072 580 788 1900
expect editor.snip.drawer_names is Snip 1|Snip 3|Snip 2
waitfor editor.snip.drawer_ready is 1
shot 08-drawer-restart
