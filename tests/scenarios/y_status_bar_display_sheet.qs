# rust-only
# generate: tests/home_fixture.py
# settings: status_size=0
# settings: panel_tools=highlighter
# env: TZ=UTC
# env: GRIMOIRE_WIFI_SCRIPT=tests/fixtures/wifi/helper.sh
# env: GRIMOIRE_SIM_ADDRS=wlan0=192.168.0.20
# The editor's Display sheet over a notebook whose toolbar stands at the top right (#337). The sheet is a full screen
# with a status bar of its own, Wi-Fi at the right end; the notebook's bar, whose Wi-Fi steps aside beside the toolbar
# the sheet hides, is not drawn over it, neither when the sheet opens nor when the next minute redraws the strip, so
# Wi-Fi shows once. Closed, the notebook's bar is back with Wi-Fi beside the toolbar. (Wi-Fi is turned on first,
# through Share, so its icon is black and display.dark counts it.)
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
drag touch 1737 260 1737 0 5
wait 400
expect editor.panel_rect is 1704 0 128 1842
expect status.groups is 50 0 189 72 1636 0 44 72
waitfor display.stale.0.0.1860.2480 is 0
action display
wait 400
expect editor.modal is display
expect status.groups is
waitfor display.stale.0.0.1860.2480 is 0
expect display.dark.1766.0.44.72 not 0
expect display.dark.1636.0.44.72 is 0
shot 01-display-sheet
clock 1795772520
wait 400
waitfor display.stale.0.0.1860.2480 is 0
expect display.dark.1766.0.44.72 not 0
expect display.dark.1636.0.44.72 is 0
shot 02-display-sheet-a-minute-on
tap panel display.done
wait 300
expect editor.modal is none
expect status.groups is 50 0 189 72 1636 0 44 72
waitfor display.stale.0.0.1860.2480 is 0
expect display.dark.1636.0.44.72 not 0
shot 03-closed-wifi-beside-the-toolbar
quit
