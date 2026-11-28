# rust-only
# generate: tests/home_fixture.py
# settings: status_size=0
# settings: panel_tools=highlighter
# env: TZ=UTC
# env: GRIMOIRE_WIFI_SCRIPT=tests/fixtures/wifi/helper.sh
# env: GRIMOIRE_SIM_ADDRS=wlan0=192.168.0.20
# The toolbar stands above a notebook's status bar (#337, the owner: "the toolbar must be above" it). Upright, a
# pinned pen's toolbar dragged to the top right: Wi-Fi, at the bar's right end, steps aside to the toolbar's left,
# whole, never under it, and once the panel settles it is dark there (the refresh itself, one of the toolbar's trail
# and Wi-Fi's old and new place, is the editor unit test's); the toolbar's buttons in the bar's rows take a finger and
# the pen, the bar left shown. Dragged back down, Wi-Fi is back at the right end. (Wi-Fi is turned
# on first, through Share, so its icon is black and display.dark counts it.)
clock 1795772460
wait 3600
tap library add
tap library add.share
wait 200
tap share wifi
wait 300
expect library.sheet is wifi
tap library wifi.radio
wait 300
expect wifi.state is connected
key 1 0
wait 300
tap share done
expect screen is library
tap library notebook.ideas
wait 800
expect screen is editor
expect status.groups is 50 0 189 72 1766 0 44 72
expect editor.panel_rect is 1704 220 128 1842
waitfor display.stale.0.0.1860.2480 is 0
drag touch 1737 260 1737 0 5
wait 400
expect editor.panel_rect is 1704 0 128 1842
expect status.groups is 50 0 189 72 1636 0 44 72
waitfor display.stale.0.0.1860.2480 is 0
expect display.dark.1636.0.44.72 not 0
shot 01-toolbar-at-the-top-wifi-beside-it
tap panel collapse
wait 300
expect editor.panel is collapsed
expect status.visible is 1
tap panel expand
wait 300
expect editor.panel is expanded
pentap panel collapse
wait 300
expect editor.panel is collapsed
expect editor.strokes is 37
expect status.visible is 1
tap panel expand
wait 300
expect editor.panel is expanded
expect status.groups is 50 0 189 72 1636 0 44 72
expect display.stale.0.0.1860.2480 is 0
drag touch 1737 30 1737 260 5
wait 400
expect editor.panel_rect is 1704 230 128 1842
expect status.groups is 50 0 189 72 1766 0 44 72
waitfor display.stale.0.0.1860.2480 is 0
expect display.dark.1766.0.44.72 not 0
expect display.dark.1636.0.44.72 is 0
shot 02-toolbar-down-wifi-home
quit
