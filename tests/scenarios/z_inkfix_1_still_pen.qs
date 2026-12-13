# settings: status_mode=1
# env: GRIMOIRE_SIM_CLOCK=script
# settings: ink_edges=solid
# settings: gray_ink=smooth
# settings: current_tool=0
# settings: draw_tool=0
# settings: pencil.size_min_mm=0.2500
# settings: pencil.size_max_mm=0.7000
# settings: pencil.opacity_min=1.0000
# settings: pencil.opacity_max=1.0000
# settings: pencil.grain=0.0000
# A still pen (2.4, the owner's ruling of 2026-12-08: only the pooling pens and the Spray build up while the pen
# stands still; brush.rs DWELL_*), with Gray ink at Smooth: the pencil at 0.7 mm and full darkness, upright and
# leaning 50 degrees, held with its samples wandering half a pixel or so either way, as a held pen's do. Its touch
# inks the spot; 240 samples more held there (1.2 s) add not a pixel. (While the pen is down the panel shows the
# stroke in the pen's quick black and white, so display.dark and display.inked agree; lifted, it settles to its
# grays.) A pass across the spot afterwards inks it again, as any pass over ink does. Through 2.4.0-beta.1 each
# sample's wander laid more dabs, and the spot darkened and spread for as long as the pen stood. (No grain and no
# charcoal: a stroke's grain and charcoal's specks follow its seed, which follows the pen's time, so their pixels
# differ from run to run; for the same reason no Dots here, whose screen is the stroke's seed's. brush.rs's tests
# hold every dry pen still, charcoal and every pencil grade among them, at its largest size in Smooth and Dots.)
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
expect editor.tool is pencil
# pencil: held 0.3 s, its touch; held 1.2 s more, not a pixel more; lifted, its grays; a pass across it
pen down 500 1200 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
wait 200
expect display.dark.470.1170.60.60 is 168
expect display.inked.470.1170.60.60 is 168
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
pen move 500.3 1199.4 1.0
pen move 499.8 1200.6 1.0
pen move 500.1 1199.4 1.0
pen move 499.7 1200.6 1.0
pen move 500.2 1199.4 1.0
pen move 500.3 1200.6 1.0
pen move 499.8 1199.4 1.0
pen move 500.1 1200.6 1.0
pen move 499.7 1199.4 1.0
pen move 500.2 1200.6 1.0
wait 200
expect display.dark.470.1170.60.60 is 168
expect display.inked.470.1170.60.60 is 168
pen up 500 1200
pen leave
wait 2000
expect display.dark.470.1170.60.60 is 173
expect display.inked.470.1170.60.60 is 192
pen line 440 1200 560 1200 60 1.0 1.0
pen leave
wait 2000
expect display.dark.470.1170.60.60 is 600
expect display.inked.470.1170.60.60 is 608
# pencil-leaning: held 0.3 s, its touch; held 1.2 s more, not a pixel more; lifted, its grays; a pass across it
pen down 1100 1200 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
wait 200
expect display.dark.1030.1130.140.140 is 732
expect display.inked.1030.1130.140.140 is 732
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
pen move 1100.3 1199.4 1.0 50 0
pen move 1099.8 1200.6 1.0 50 0
pen move 1100.1 1199.4 1.0 50 0
pen move 1099.7 1200.6 1.0 50 0
pen move 1100.2 1199.4 1.0 50 0
pen move 1100.3 1200.6 1.0 50 0
pen move 1099.8 1199.4 1.0 50 0
pen move 1100.1 1200.6 1.0 50 0
pen move 1099.7 1199.4 1.0 50 0
pen move 1100.2 1200.6 1.0 50 0
wait 200
expect display.dark.1030.1130.140.140 is 732
expect display.inked.1030.1130.140.140 is 732
pen up 1100 1200
pen leave
wait 2000
expect display.dark.1030.1130.140.140 is 560
expect display.inked.1030.1130.140.140 is 1623
pen line 960 1200 1240 1200 60 1.0 1.0 50 0
pen leave
wait 2000
expect display.dark.1030.1130.140.140 is 560
expect display.inked.1030.1130.140.140 is 5216
expect editor.live_matches_render is 1
shot 01-held-spots
