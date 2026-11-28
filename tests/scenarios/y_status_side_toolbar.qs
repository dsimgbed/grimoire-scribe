# rust-only
# generate: tests/home_fixture.py
# settings: status_size=0
# settings: panel_tools=highlighter
# env: TZ=UTC
# env: GRIMOIRE_WIFI_SCRIPT=tests/fixtures/wifi/helper.sh
# A pinned pen's taller toolbar sideways (#337): from row 41, in the status bar's rows, beside the page on the right,
# with Wi-Fi at the top of the right margin beside it (side mode). The toolbar stands above the bar (the owner: "the
# toolbar must be above the sideways statusbar"): drawn whole, and its buttons in the bar's rows take a finger and
# the pen, the bar left as it was. Then the same toolbar dragged to row 0 beside the page: Wi-Fi still beside it.
clock 1795772460
wait 3600
tap library notebook.ideas
wait 800
expect screen is editor
rotate 1
wait 800
expect editor.panel_rect is 1962 41 128 1819
expect status.look is side 50 0 189 72 2386 0 44 72
waitfor display.stale.0.0.2480.1860 is 0
expect display.dark.1938.0.542.72 not 311
shot 01-pinned-pen-beside-wifi
# (the collapse button's centre is below the bar's rows: these taps are at row 57, in them)
expect editor.panel_at.2053.57 is collapse
tap 2053 57
wait 300
expect editor.panel is collapsed
expect status.visible is 1
tap panel expand
wait 300
expect editor.panel is expanded
pentap 2053 57
wait 300
expect editor.panel is collapsed
expect editor.strokes is 37
expect status.visible is 1
tap panel expand
wait 300
expect editor.panel is expanded
expect editor.panel_rect is 1962 41 128 1819
waitfor display.stale.0.0.2480.1860 is 0
drag touch 1995 60 1995 19 5
wait 400
expect editor.panel_rect is 1962 0 128 1819
expect status.look is side 50 0 189 72 2386 0 44 72
waitfor display.stale.0.0.2480.1860 is 0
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
shot 02-toolbar-at-the-top
# Turned upright with the toolbar at the top, the band: the toolbar in its rows has Wi-Fi step aside to its left,
# whole, never under it, and the band round both.
rotate 0
wait 800
expect status.look is band
expect editor.panel_rect is 1732 0 128 1842
expect status.groups is 50 0 189 72 1664 0 44 72
waitfor display.stale.0.0.1860.2480 is 0
shot 03-upright-wifi-beside-the-toolbar
quit
