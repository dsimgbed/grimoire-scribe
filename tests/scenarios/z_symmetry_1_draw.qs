# settings: status_mode=1
# settings: shortcuts_enabled=1
# copy: tests/fixtures/symmetry-key .
# rust-only
# Symmetry (#401): the symmetry action (Y here) steps off, left-right, top-bottom, four ways and off again, saying
# each in a toast. A stroke drawn is kept with a copy mirrored about the page's vertical centre line (x to 1860 - x),
# its horizontal one (y to 2480 - y), or both (three copies), ordinary strokes of the same pen with seeds of their
# own; one undo takes the stroke and its copies off and one redo puts them back. The copies are drawn as the pen
# moves (#429): the stroke's own frames stay its own size and go first, and each copy's new box goes out alone in a
# fast refresh after them, the same size at the copy's place (tests/scenarios/z_symmetry_6_live.qs checks the ink
# there while the pen is down). The guide (a light dashed line on each centre line) is on the screen only: the page
# canvas is its strokes drawn afresh with it showing, and a grayscale refresh takes it off clean when Symmetry goes
# off.
wait 300
tap library add
tap library add.new-notebook
wait 100
tap library paper.0
wait 100
tap 1564 2254
wait 300
expect screen is editor
expect editor.symmetry is off
expect editor.guide is none
# (the paper's rules alone where the guides go: a stretch of each line)
expect display.dark.926.1000.8.200 is 48
expect display.dark.1000.1234.200.8 is 400
# left-right: the guide down the middle
key 21 0
wait 100
expect toast is Symmetry: Left-right
expect editor.symmetry is left-right
expect settings.symmetry is 1
expect editor.guide is 928 0 4 2480
expect display.dark.926.1000.8.200 not 48
expect display.dark.1000.1234.200.8 is 400
expect editor.live_matches_render is 1
shot 01-guide-left-right
# a stroke: its own frames, each followed by the copy's new box alone
pen down 300 600 0.6
pen move 400 640 0.6
pen move 500 700 0.6
pen move 600 780 0.6
expect display.presents not -1
pen move 700 800 0.6
# (the copy's box a pixel or two off the exact mirror of the stroke's: a dab's box rounds outward on both sides)
expect display.presents is fast 595 774 112 34, fast 1155 774 112 34
pen up 700 800
# (nothing left to send at the lift: the copy was on the panel with the stroke's last frame)
expect display.presents is
pen leave
wait 700
expect editor.strokes is 2
expect editor.symmetry_last is 1
expect editor.symmetry_shows is 2
expect editor.stroke.0 is 300 600 700 800 inkpen tip 1
expect editor.stroke.1 is 1560 600 1160 800 inkpen tip 1
expect editor.seeds_distinct is 1
expect editor.undo_kind is add
expect editor.live_matches_render is 1
wait 1000
expect display.stale.0.300.1500.1800 is 0
shot 02-left-right
tap panel undo
wait 300
expect editor.strokes is 0
expect editor.live_matches_render is 1
tap panel redo
wait 300
expect editor.strokes is 2
expect editor.live_matches_render is 1
# top-bottom
key 21 0
wait 100
expect toast is Symmetry: Top-bottom
expect editor.guide is 0 1238 1860 4
expect display.dark.926.1000.8.200 is 48
expect display.dark.1000.1234.200.8 not 400
pen line 300 900 650 500 30 0.7 0.7
wait 700
expect editor.strokes is 4
expect editor.stroke.2 is 300 900 649 501 inkpen tip 1
expect editor.stroke.3 is 300 1580 649 1979 inkpen tip 1
expect editor.live_matches_render is 1
# four ways: four strokes from one
key 21 0
wait 100
expect toast is Symmetry: Four ways
expect editor.guide is 928 0 4 2480;0 1238 1860 4
pen curve 450 750 60 40 0.7 2
wait 700
expect editor.strokes is 8
expect editor.symmetry_last is 3
expect editor.stroke.4 is 450 750 809 749 inkpen tip 1
expect editor.stroke.5 is 1410 750 1051 749 inkpen tip 1
expect editor.stroke.6 is 450 1730 809 1731 inkpen tip 1
expect editor.stroke.7 is 1410 1730 1051 1731 inkpen tip 1
expect editor.seeds_distinct is 1
expect editor.live_matches_render is 1
shot 03-four-ways
tap panel undo
wait 300
expect editor.strokes is 4
expect editor.live_matches_render is 1
tap panel redo
wait 300
expect editor.strokes is 8
expect editor.live_matches_render is 1
# off: the guide taken off clean, and a stroke is one stroke again
key 21 0
wait 100
expect toast is Symmetry: Off
expect editor.guide is none
expect display.dark.926.1000.8.200 is 48
expect display.stale.926.1000.8.200 is 0
expect display.dark.1000.1234.200.8 is 400
expect display.stale.1000.1234.200.8 is 0
pen line 300 1000 600 1050 20 0.7 0.7
wait 700
expect editor.strokes is 9
expect editor.live_matches_render is 1
# left-right again, kept for the next start (z_symmetry_2_reopen)
key 21 0
wait 100
expect settings.symmetry is 1
quit
