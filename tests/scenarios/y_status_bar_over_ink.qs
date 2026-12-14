# rust-only
# generate: tests/home_fixture.py
# settings: status_size=0
# env: TZ=UTC
# A notebook's status bar is drawn over its page with no background (#337: the plain bar again, as before its band).
# Ink written in the bar's rows (a line inside them, a zigzag across their lower edge, between the bar's two groups)
# goes into the page and shows through the bar: while the pen writes (its live frames reach the bar's rows) and after
# the settle, the time and the date standing as they were. A tap on the bar hides it, and the ink there shows alone;
# a tap on the top strip brings it back. Each tap sets status_on (settings.status_on reads the app's settings; that
# the tap writes settings.ini is the editor unit test's). Hidden, the notebook closed and opened again: still hidden
# (the owner: "make the status bar save the previous setting on/off when in notebooks"), and a tap on the top strip
# brings the bar back over the ink. Sideways the bar runs across the top,
# over the page and the desk, the page showing through it there too. Then the bar on Settings > Sleep & Clock >
# Status bar and on Files. The clock is held still, so the shots are the same on every run.
clock 1795772460
wait 3600
expect screen is library
tap library notebook.ideas
wait 800
expect screen is editor
expect status.visible is 1
expect status.zone is 0 0 1860 72
expect status.groups is 50 0 189 72 0 0 0 0
waitfor display.stale.0.0.1860.2480 is 0
# (the strip's dark pixels on the panel: the bar's own, the time and the date)
expect display.dark.0.0.1860.72 is 2164
expect display.dark.50.0.250.72 is 2052
shot 01-notebook-bar
expect editor.strokes is 37
# (and, the bar hidden, the page's own there before anything is written: none. The ink written below is counted as
# not none, since a stroke's anti-aliased edge differs by a few pixels from run to run)
tap 600 36
wait 400
expect status.visible is 0
expect settings.status_on is 0
expect display.dark.0.0.1860.72 is 0
tap 600 36
wait 400
expect status.visible is 1
expect settings.status_on is 1
expect display.dark.0.0.1860.72 is 2164
pen line 500 22 1050 48 40 0.7 0.7
wait 200
pen down 1100 24 0.7
pen move 1160 70 0.7
pen move 1220 116 0.7
pen move 1280 70 0.7
pen move 1340 24 0.7
pen move 1400 70 0.7
pen move 1460 116 0.7
wait 100
# mid stroke: the zigzag's live frames on the panel in the bar's rows
expect display.pen_mode is 1
expect display.dark.1100.0.300.72 not 0
pen move 1520 70 0.7
pen move 1580 24 0.7
pen move 1640 70 0.7
pen move 1700 116 0.7
pen up 1700 116
wait 300
pen leave
wait 2500
expect editor.strokes is 39
expect display.stale.0.0.1860.2480 is 0
# the ink through the bar, the time and the date as they were
expect display.dark.400.0.1300.72 not 0
expect display.dark.50.0.250.72 is 2052
shot 02-bar-over-ink
tap 600 36
wait 400
expect status.visible is 0
expect status.zone is 0 0 0 0
expect display.stale.0.0.1860.2480 is 0
expect display.dark.400.0.1300.72 not 0
expect display.dark.50.0.250.72 is 0
shot 03-dismissed
tap 600 36
wait 400
expect status.visible is 1
expect display.stale.0.0.1860.2480 is 0
expect display.dark.50.0.250.72 is 2052
shot 04-bar-back
# hidden, the notebook left and opened again: still hidden, the ink in the bar's rows showing; a tap on the top
# strip brings the bar back over it, saved
tap 600 36
wait 400
expect status.visible is 0
expect settings.status_on is 0
tap panel library
wait 600
expect screen is library
expect status.visible is 1
tap library notebook.ideas
wait 800
expect screen is editor
expect status.visible is 0
expect status.zone is 0 0 0 0
expect status.groups is
expect settings.status_on is 0
expect editor.strokes is 39
waitfor display.stale.0.0.1860.2480 is 0
expect display.dark.400.0.1300.72 not 0
expect display.dark.50.0.250.72 is 0
shot 05-reopened-dismissed
tap 600 36
wait 400
expect status.visible is 1
expect settings.status_on is 1
expect display.stale.0.0.1860.2480 is 0
expect display.dark.50.0.250.72 is 2052
shot 06-reopened-bar-over-ink
# sideways: the bar across the top over the page and the desk beside it, the ink at the page's top showing through;
# a tap hides it, and another brings it back. Its groups lie over the desk, whose dither is a quarter black (issue
# #430): their dark pixels count with the desk's, and with the bar hidden the rect shows the desk alone (display.desk).
rotate 1
wait 800
expect status.visible is 1
expect status.zone is 0 0 2480 72
expect status.groups is 50 0 189 72 0 0 0 0
waitfor display.stale.0.0.2480.1860 is 0
expect display.dark.50.0.250.72 is 6042
expect display.dark.600.0.1300.72 not 0
shot 07-sideways-bar-over-ink
tap 1000 36
wait 400
expect status.visible is 0
expect settings.status_on is 0
expect display.stale.0.0.2480.1860 is 0
expect display.desk.50.0.250.72 is 0
expect display.dark.600.0.1300.72 not 0
shot 08-sideways-dismissed
tap 1000 36
wait 400
expect status.visible is 1
expect settings.status_on is 1
expect display.dark.50.0.250.72 is 6042
rotate 0
wait 500
# the bar outside a notebook: Settings > Sleep & Clock > Status bar, and Files
tap panel library
wait 600
expect screen is library
tap library settings
wait 300
tap library settings.cat.2
wait 100
tap library status-bar
wait 300
shot 09-settings-status-bar
tap library display.done
wait 300
expect library.sheet is none
tap library app.files
wait 600
shot 10-files
quit
