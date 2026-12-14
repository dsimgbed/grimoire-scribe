# rust-only
# The toolbar's strip on the desk (issue #430), sideways: an upright page shows whole at 0.75 (landscape_fit, the
# default) with the desk left and right of it (columns 0..542 and 1938..2480), and the toolbar in the desk to the
# right. The desk is an ordered dither of pure black and white fixed to the screen (editor.rs desk_px), so where the
# toolbar leaves it (folded, dragged) and where a pinch draws it (its fast frames, its settle), it shows exactly the
# dither (display.desk 0), whatever refreshes drew it, and nothing flashes. Live view is off, so the drag's steps
# are fast frames. The rects read keep clear of the toolbar and of the status bar's groups at the top left (50..239),
# which are not the desk.
clock 1700000000
wait 3600
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 400
expect screen is editor
rotate 1
wait 1200
expect size is 2480x1860
expect editor.scale is 0.75
expect editor.panel_rect is 1962 126 128 1734
wait 300
expect display.presents not -1
expect display.desk.0.72.542.1788 is 0
expect display.desk.2090.0.390.1860 is 0
expect display.desk.1938.0.24.1860 is 0
expect display.desk.1962.0.128.126 is 0
# 1. Folded: the desk the toolbar stood on, below the folded box and the sliver left of it.
tap panel collapse
wait 600
expect editor.panel_rect is 1970 126 120 120
expect display.presents is fast 2016 128 74 76, ui 1962 126 128 1734
expect display.desk.1962.246.128.1614 is 0
expect display.desk.1962.126.8.120 is 0
expect display.stale.1962.246.128.1614 is 0
shot 01-folded
# unfolded: the toolbar covers the desk again
tap panel expand
wait 600
expect editor.panel_rect is 1962 126 128 1734
expect display.presents is ui 1962 126 128 1734
expect editor.layers is ok
# 2. Dragged up to the top and down again: fast frames, then the release's grays refresh.
touch down 1995 166
wait 100
touch move 1995 100
wait 100
touch move 1995 40
wait 100
touch up 1995 40
wait 600
expect editor.panel_rect is 1962 0 128 1734
expect display.presents is fast 1962 60 128 1800, fast 1962 0 128 1794, ui 1962 0 128 1860
expect display.desk.1962.1734.128.126 is 0
# (the desk the toolbar left, drawn by its fast frames, beside the desk the flashing refresh drew: one look)
expect display.waves.1962.1734.128.126 is gc16 8303, du 7825
touch down 1995 40
wait 100
touch move 1995 166
wait 100
touch up 1995 166
wait 600
expect editor.panel_rect is 1962 126 128 1734
expect display.presents is fast 1962 0 128 1860, ui 1962 0 128 1860
expect display.desk.1962.0.128.126 is 0
expect display.desk.1938.0.24.1860 is 0
expect display.desk.2090.0.390.1860 is 0
expect display.stale.1938.0.542.126 is 0
expect editor.layers is ok
shot 02-dragged
# 3. A pinch in a little, the desk still beside the page: its settle, a grays refresh of the whole screen, draws the
# desk where it lies on the screen now, the dither in place; then back out to the whole page. No flash.
pinch 1240 930 300 360 3
wait 800
expect editor.zoomed is 1
expect display.presents is ui 0 0 2480 1860
expect display.desk.0.100.200.1700 is 0
expect display.desk.2280.100.200.1700 is 0
expect display.stale.0.100.200.1700 is 0
pinch 1240 930 360 300 3
wait 800
expect editor.zoomed is 0
expect editor.scale is 0.75
expect display.presents is ui 0 0 2480 1860
expect display.desk.0.72.542.1788 is 0
expect display.desk.2090.0.390.1860 is 0
expect display.desk.1938.0.24.1860 is 0
expect display.desk.1962.0.128.126 is 0
expect display.stale.0.72.542.1788 is 0
expect editor.layers is ok
shot 03-zoomed-back-out
