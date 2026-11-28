# rust-only
# generate: tests/home_fixture.py
# settings: status_size=0
# env: TZ=UTC
# env: GRIMOIRE_SIM_CLOCK=script
# env: GRIMOIRE_WIFI_SCRIPT=tests/fixtures/wifi/helper.sh
# Side mode (#337, the owner: "in sideways view, since it just blends, can't we do a mode there where the info goes on
# the verymost left and right sides so there's not a visible status bar blocking the top of the page?", then "A and
# automatic for now"): sideways, with the page shown whole, the time and the date stand at the top of the left margin
# and Wi-Fi at the top of the right one (the simulator has no battery and no Bluetooth), each in a box as wide as its
# group is at its widest, on the desk's gray, with no band over the page. Ink written at the page's top is the page's
# and shows, the boxes settled on the panel throughout (the unit tests hold the rule that no fast frame or grown pen
# region reaches a box, with strokes at the page's very edge). The minute's refresh is the two boxes, each its own grays
# refresh. A tap on a group hides both, saved, and a tap where one would be brings them back; a tap at the top of the
# page is the page's. Pinched in until the desk cannot hold them, the band is back over the page, and its minute is the
# strip's; pinched out again, side mode. The toolbar put down in the top right corner moves Wi-Fi under the time: its
# box there takes a tap too, and the minute refreshes both boxes in one, the left margin alone.
clock 1795772460
wait 1300
wait 2300
tap library notebook.ideas
wait 800
expect screen is editor
rotate 1
wait 800
expect editor.panel_rect is 1962 126 128 1734
expect status.widths is 189 44
expect status.look is side 50 0 189 72 2386 0 44 72
expect status.zone is 50 0 2380 72
waitfor display.stale.0.0.2480.1860 is 0
expect display.dark.0.0.542.72 is 1696
expect display.dark.1938.0.542.72 is 311
expect display.dark.542.0.1396.72 is 0
shot 01-side-mode
# ink at the page's top, in the rows the band would cover: the boxes stay settled on the panel while it is written
pen line 600 22 1400 48 40 0.7 0.7
wait 200
pen down 1500 24 0.7
pen move 1560 70 0.7
pen move 1620 116 0.7
pen move 1680 70 0.7
pen move 1740 24 0.7
wait 100
expect display.pen_mode is 1
expect display.stale.50.0.189.72 is 0
expect display.stale.2386.0.44.72 is 0
pen up 1740 24
wait 300
pen leave
wait 2500
waitfor display.stale.0.0.2480.1860 is 0
expect editor.strokes is 39
expect display.dark.542.0.1396.72 not 0
expect display.dark.0.0.542.72 is 1696
expect display.dark.1938.0.542.72 is 311
shot 02-ink-at-the-top
# a minute on: the two boxes, each its own grays refresh
expect display.presents not -1
wait 2000
expect display.presents is
clock 1795772520
wait 200
expect display.presents is ui 50 0 189 72, ui 2386 0 44 72
wait 2000
expect display.presents is
# a tap at the top of the page is the page's; a tap on the time hides both groups (saved), a tap where Wi-Fi would be
# brings them back, and a tap on it hides them again
tap 900 36
wait 400
expect status.visible is 1
expect settings.status_on is 1
expect display.presents not -1
tap 200 36
wait 400
expect status.visible is 0
expect settings.status_on is 0
expect display.presents is ui 50 0 189 72, ui 2386 0 44 72
expect display.stale.0.0.2480.1860 is 0
expect display.dark.0.0.542.72 is 0
expect display.dark.1938.0.542.72 is 0
expect display.dark.542.0.1396.72 not 0
shot 03-hidden
tap 2440 36
wait 400
expect status.visible is 1
expect settings.status_on is 1
expect display.presents is ui 50 0 189 72, ui 2386 0 44 72
expect display.dark.1938.0.542.72 is 311
tap 2440 36
wait 400
expect status.visible is 0
tap 100 36
wait 400
expect status.visible is 1
expect display.stale.0.0.2480.1860 is 0
# pinched in until the desk is too narrow for the groups: the band, over the page, and its minute the strip's
pinch 1240 60 300 600 6
wait 400
waitfor display.stale.0.0.2480.1860 is 0
expect status.look is band
expect status.zone is 0 0 2480 72
expect display.dark.0.0.2480.72 is 2104
shot 04-zoomed-in-band
expect display.presents not -1
wait 2000
expect display.presents is
clock 1795772580
wait 200
expect display.presents is ui 0 0 2480 72
# pinched out to the whole page: side mode again
pinch 1240 900 700 300 6
wait 400
waitfor display.stale.0.0.2480.1860 is 0
expect status.look is side 50 0 189 72 2386 0 44 72
expect display.dark.542.0.1396.72 not 0
# the toolbar put down in the top right corner: Wi-Fi under the time, its box a tap's, and the minute one refresh of
# both, in the left margin
drag touch 1995 140 2385 14 5
wait 400
expect editor.panel_rect is 2352 0 128 1734
waitfor display.stale.0.0.2480.1860 is 0
expect status.look is side 50 0 189 72 50 72 44 72
expect display.dark.0.0.542.144 is 2103
expect display.dark.1938.0.414.72 is 0
shot 05-toolbar-in-the-corner
expect display.presents not -1
wait 2000
expect display.presents is
clock 1795772640
wait 200
expect display.presents is ui 50 0 189 144
tap 70 108
wait 400
expect status.visible is 0
tap 70 108
wait 400
expect status.visible is 1
expect display.stale.0.0.2480.1860 is 0
quit
