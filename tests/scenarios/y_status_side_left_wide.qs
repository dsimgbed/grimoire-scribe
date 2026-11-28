# rust-only
# generate: tests/home_fixture.py
# settings: theme=classic
# settings: status_size=2
# settings: clock_12h=1
# settings: language=es
# settings: panel_tools=highlighter
# settings: panel_x=40
# settings: panel_y=220
# env: TZ=UTC
# env: GRIMOIRE_SIM_CLOCK=script
# env: GRIMOIRE_WIFI_SCRIPT=tests/fixtures/wifi/helper.sh
# Side mode with the toolbar on the left (#337): a pinned pen's toolbar beside the page on the left, from row 41,
# leaves the time and the date 316 px at the top of the left margin; Classic's large bar on the 12-hour clock in
# Spanish is wider than that at its widest, so they stand under Wi-Fi in the right margin instead, right aligned as
# Wi-Fi is; their box there takes a tap, and the minute's refresh is one of both boxes, the right margin alone.
clock 1795772460
wait 1300
wait 2300
expect library.sheet is none
tap library notebook.ideas
wait 800
expect screen is editor
rotate 1
wait 800
expect editor.panel_rect is 390 41 128 1819
expect status.widths is 372 57
expect status.look is side 2058 92 372 92 2373 0 57 92
waitfor display.stale.0.0.2480.1860 is 0
expect display.dark.0.0.390.184 is 0
expect display.dark.2058.92.372.92 not 0
expect display.dark.2058.92.30.92 is 0
expect display.dark.2400.92.30.92 not 0
shot 01-toolbar-left-time-on-the-right
expect display.presents not -1
wait 2000
expect display.presents is
clock 1795772520
wait 200
expect display.presents is ui 2058 0 372 184
tap 2200 138
wait 400
expect status.visible is 0
expect settings.status_on is 0
expect display.dark.2058.92.372.92 is 0
tap 2200 138
wait 400
expect status.visible is 1
expect display.stale.0.0.2480.1860 is 0
quit
