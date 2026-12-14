# settings: status_mode=1
# env: GRIMOIRE_SIM_CLOCK=script
# settings: ink_edges=solid
# settings: gray_ink=dots
# settings: panel_tools=marker
# settings: current_tool=7
# settings: draw_tool=7
# The marker's real ink (2.4, brush.rs TIP_MARKER_INK, MARKER_*; the owner's pick of 2026-12-08, the solid line),
# at the defaults, Ink edges at Solid and Gray ink at Dots: its quick sizes run 0.5 to 3.5 mm, 1.2 mm in the middle
# and in use (its default). A line is 2.3's solid black line: along its middle every pixel black, never screened
# into dots, and no gray beside it (display.inked counts what display.dark does). Held still it pools a little, a
# spot a little wider than the line; held three times as long the spot is no bigger. New strokes take real ink's
# variant 1. Through 2.4.0-beta.1 its sizes ran 0.45 to 1.8 mm (0.9 the default), and 2.4's test builds drew the
# variant as a gray of random dots, then as a dark core with a soft gray edge.
# rust-only
wait 3600
clock 1700000000
tap library add
tap library add.new-notebook
wait 100
tap library paper.1
wait 100
tap 1564 2254
wait 400
expect screen is editor
expect editor.tool is marker
expect settings.marker.size_min_mm is 0.9000
expect settings.marker.size_max_mm is 1.2000
touch down 1768 466
wait 700
touch up 1768 466
wait 200
expect editor.quicksize is marker
expect editor.quicksize.chip.0 is 0.5 mm
expect editor.quicksize.chip.1 is 0.8 mm
expect editor.quicksize.chip.2 is 1.2 mm
expect editor.quicksize.chip.3 is 2 mm
expect editor.quicksize.chip.4 is 3.5 mm
expect editor.quicksize.current is 2
shot 01-marker-sizes
tap panel quicksize.2
wait 200
expect editor.quicksize is 0
pen line 300 700 1300 700 100 0.55 0.55
pen leave
wait 2000
expect editor.stroke_tip is 1
expect display.dark.500.698.600.5 is 3000
expect display.dark.500.680.600.40 is 7800
expect display.inked.500.680.600.40 is 7800
pen line 500 1100 500 1100 200 0.55 0.55
pen leave
wait 2000
expect display.dark.470.1070.60.60 is 256
expect display.inked.470.1070.60.60 is 256
pen line 1100 1100 1100 1100 600 0.55 0.55
pen leave
wait 2000
expect display.dark.1070.1070.60.60 is 256
expect display.inked.1070.1070.60.60 is 256
expect editor.live_matches_render is 1
shot 02-line-and-taps
