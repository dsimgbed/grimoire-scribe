# rust-only
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20
# The toolbar's strip on the desk (issue #430): a landscape page on the upright screen rests at 0.75 with the desk
# above and below it (rows 0..542 and 1938..2480). The desk was a flat gray, 205, and on the panel a mid gray drawn
# back by a grays refresh (GL16) after the toolbar stood on it came out a lighter shade than the desk the page's
# flashing refresh (GC16) drew: a vertical drag of the toolbar left a strip of its width above and below it. The desk
# is now an ordered dither of pure black and white fixed to the screen (editor.rs desk_px), which every waveform
# draws the same, so whatever refreshes give it back it shows one look, and nothing flashes for it. display.desk
# counts the pixels of a rect the panel shows other than the dither (0: the desk exactly, black and white alone);
# display.waves says which waveform last drove them (a mix now, the same pixels). Live view is on: its chip moves
# with the toolbar (each step of a drag is a grays refresh then), and the browser is sent the desk as the panel
# shows it. The rects read keep clear of the toolbar, the chip (to its left, 1654..1696) and the status bar's
# groups (rows 0..72), which are not the desk.
# (the clock held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 3600
tap library add
tap library add.share
wait 300
tap share live
wait 300
expect live.on is 1
tap share done
wait 300
tap library add
tap library add.new-notebook
wait 200
tap library new.landscape
wait 100
tap library create
wait 600
expect screen is editor
expect editor.page_size is 2480x1860
expect editor.scale is 0.75
expect editor.panel_rect is 1704 220 128 1734
wait 300
expect display.presents not -1
# At rest: the desk above the page and below the toolbar.
expect display.desk.0.100.1600.442 is 0
expect display.desk.0.1960.1860.520 is 0
expect live.stale.0.100.1600.442 is 0
# 1. Dragged down onto the desk below: grays refreshes, no flash; the desk it left above the page is the desk.
touch down 1737 260
wait 100
touch move 1737 400
wait 100
touch move 1737 600
wait 100
touch move 1737 700
wait 100
touch up 1737 700
wait 600
expect editor.panel_rect is 1704 660 128 1734
expect display.presents is ui 1654 220 178 1874, ui 1654 360 178 1934, ui 1654 560 178 1834, ui 1704 220 128 2174
expect display.desk.1704.100.128.442 is 0
expect display.desk.0.100.1860.442 is 0
expect display.desk.0.1938.1650.542 is 0
expect display.desk.0.2400.1860.80 is 0
# (the desk above the toolbar's old place, drawn by the page's flashing refresh where the toolbar never stood and by
# grays refreshes where it did: one look, black and white alone)
expect display.waves.1704.100.128.442 is gc16 32989, gl16 23587
expect display.stale.0.100.1860.442 is 0
expect live.stale.0.100.1860.442 is 0
expect editor.layers is ok
shot 01-dragged-down
# 2. Back up: the desk it left below it, the toolbar's column under it and both sides of it alike.
touch down 1737 700
wait 100
touch move 1737 500
wait 100
touch move 1737 400
wait 100
touch up 1737 400
wait 600
expect editor.panel_rect is 1704 360 128 1734
expect display.presents is ui 1654 460 178 1934, ui 1654 360 178 1834, ui 1704 360 128 2034
expect display.desk.1704.2094.128.386 is 0
expect display.desk.0.1938.1700.542 is 0
expect display.desk.1840.1938.20.542 is 0
expect display.desk.1704.100.128.260 is 0
expect display.desk.0.100.1640.442 is 0
expect display.stale.0.1938.1704.542 is 0
expect live.stale.1704.100.128.260 is 0
expect live.stale.1704.2094.128.386 is 0
expect editor.layers is ok
shot 02-dragged-up
# 3. Folded: the desk under where the toolbar stood, right of the folded box and below it.
tap panel collapse
wait 600
expect editor.panel_rect is 1712 360 120 120
expect display.presents is fast 1758 362 74 76, ui 1654 360 178 1734
expect display.desk.1712.480.120.62 is 0
expect display.desk.1704.1938.128.542 is 0
expect display.stale.1704.1938.128.542 is 0
# unfolded: the toolbar covers the desk again
tap panel expand
wait 600
expect editor.panel_rect is 1704 360 128 1734
expect display.presents is ui 1654 360 178 1734
expect editor.layers is ok
# 4. The tool picker, open over the desk above the page and closed again.
tap panel tool-picker
wait 400
expect editor.modal is tools
expect display.presents is fast 1718 448 100 100, ui 568 360 1250 998
tap 900 1500
wait 600
expect editor.modal is none
expect display.presents is ui 568 360 1264 1734
expect display.desk.568.360.1080.182 is 0
expect display.desk.0.100.1640.442 is 0
expect display.stale.0.100.1640.442 is 0
expect live.stale.0.100.1640.442 is 0
expect editor.layers is ok
shot 03-picker-closed
