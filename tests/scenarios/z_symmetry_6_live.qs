# settings: status_mode=1
# settings: shortcuts_enabled=1
# copy: tests/fixtures/symmetry-key .
# rust-only
# Symmetry drawn live (2.4, #429): each copy of a stroke (#401) is drawn as the pen moves, not at the lift. While the
# pen is still down the panel shows the same ink at each mirrored place (each copy's box in a fast refresh of its own:
# editor.symmetry_shows), and none where no copy goes; the page holds no stroke until the lift, which keeps the stroke
# and its copies as they were shown (the page canvas is them drawn afresh, the panel still dark where they are).
# Left-right, top-bottom and four ways, on blank paper, each stroke in the page's top left quarter; the checks keep
# clear of the guides (x 928 to 932, y 1238 to 1242), the toolbar (from x 1700) and the strokes before.
wait 300
tap library add
tap library add.new-notebook
wait 100
tap library paper.4
wait 100
tap 1564 2254
wait 300
expect screen is editor
expect editor.paper is 4
# left-right: x to 1860 - x
key 21 0
wait 1600
expect editor.symmetry is left-right
expect display.dark.1300.420.300.240 is 0
expect display.dark.200.1300.700.700 is 0
expect display.dark.960.1300.680.700 is 0
pen down 300 500 0.6
pen move 350 520 0.6
pen move 400 540 0.6
pen move 450 560 0.6
pen move 500 580 0.6
wait 100
expect editor.strokes is 0
expect editor.symmetry_shows not 0
expect display.dark.260.460.280.160 not 0
expect display.dark.1320.460.280.160 not 0
expect display.dark.200.1300.700.700 is 0
expect display.dark.960.1300.680.700 is 0
pen move 520 600 0.6
pen up 520 600
pen leave
wait 700
expect editor.strokes is 2
expect editor.symmetry_last is 1
expect editor.stroke.1 is 1560 500 1340 600 inkpen tip 1
expect display.dark.1320.460.280.160 not 0
expect editor.live_matches_render is 1
shot 01-left-right
# top-bottom: y to 2480 - y
key 21 0
wait 1600
expect editor.symmetry is top-bottom
pen down 300 750 0.6
pen move 350 770 0.6
pen move 400 790 0.6
pen move 450 810 0.6
pen move 500 830 0.6
wait 100
expect editor.strokes is 2
expect display.dark.260.710.280.160 not 0
expect display.dark.260.1610.280.160 not 0
expect display.dark.1000.700.640.500 is 0
pen move 520 850 0.6
pen up 520 850
pen leave
wait 700
expect editor.strokes is 4
expect editor.stroke.3 is 300 1730 520 1630 inkpen tip 1
expect display.dark.260.1610.280.160 not 0
expect editor.live_matches_render is 1
shot 02-top-bottom
# four ways: three copies, one in each other quarter
key 21 0
wait 1600
expect editor.symmetry is four-ways
pen down 300 1000 0.6
pen move 350 1020 0.6
pen move 400 1040 0.6
pen move 450 1060 0.6
pen move 500 1080 0.6
wait 100
expect editor.strokes is 4
expect display.dark.260.960.280.160 not 0
expect display.dark.1320.960.280.160 not 0
expect display.dark.260.1360.280.160 not 0
expect display.dark.1320.1360.280.160 not 0
pen move 520 1100 0.6
pen up 520 1100
pen leave
wait 700
expect editor.strokes is 8
expect editor.symmetry_last is 3
expect editor.seeds_distinct is 1
expect display.dark.1320.960.280.160 not 0
expect display.dark.260.1360.280.160 not 0
expect display.dark.1320.1360.280.160 not 0
expect editor.live_matches_render is 1
shot 03-four-ways
tap panel undo
wait 300
expect editor.strokes is 4
expect editor.live_matches_render is 1
quit
