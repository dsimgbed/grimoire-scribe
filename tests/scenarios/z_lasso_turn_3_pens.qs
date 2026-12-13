# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# A turned selection looks like the selection turned, for the pens whose look has a direction (issue #375): the
# calligraphy pen's broad edge (held upright, its pen leans to the bottom right: the edge rises to the right at
# 45 degrees), the highlighter's fixed vertical edge and the fountain pen's italic nib at 40 degrees. A turn gives
# such a stroke the tip variant that draws it turned (docs/FORMAT.md, Tip variants; editor.stroke_tip is the newest
# stroke's): a diagonal calligraphy stroke drawn thick, turned a quarter, is drawn thick still (with the edge as it
# was it would be a hairline); a highlighter stroke laid across, stood up, is as wide as it was tall (with the
# vertical edge it would be a thin line: shot 02). The fountain pen's four nibs come and go with the turns, and five
# quarter turns give back the very page one gave. display.dark counts what the panel shows dark in a row across a
# stroke.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
# (the fountain pen, which no action or picker offers since 2.4: the strokes older notebooks hold)
tool fountain
pen line 300 600 900 600 30 0.7
pen leave
action tool:calligraphy
pen line 300 1000 700 1400 30 0.7
pen leave
action tool:highlighter
pen line 300 1600 900 1600 30 1.0
pen leave
wait 100
expect editor.strokes is 3
expect editor.stroke_tip is 1
# across the diagonal calligraphy stroke, as drawn: thick (its edge across its way)
expect display.dark.400.1200.200.1 is 35
shot 01-drawn
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
# the calligraphy stroke, a quarter turn clockwise: it runs down to the left now, and its edge turned with it
pen down 250 950
pen move 760 950
pen move 760 1450
pen move 250 1450
pen up 250 960
wait 100
expect editor.selected is 1
tap panel select.rotate-right
wait 100
expect editor.sel_turn is right
expect editor.stroke_tip is 1
expect editor.live_matches_render is 1
tap panel select.done
wait 300
expect display.dark.400.1200.200.1 is 35
# the highlighter stroke, a quarter turn counterclockwise: stood up, its edge laid flat
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
pen down 250 1540
pen move 960 1540
pen move 960 1660
pen move 250 1660
pen up 250 1550
wait 100
expect editor.selected is 1
expect editor.stroke_tip is 1
expect editor.page_sig_keep is kept
tap panel select.rotate-left
wait 100
expect editor.sel_turn is left
expect editor.stroke_tip is 2
expect editor.live_matches_render is 1
tap panel select.done
wait 300
shot 02-turned
# the fountain pen stroke: its nib's four angles, and five quarter turns giving back what one gave
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
pen down 250 540
pen move 960 540
pen move 960 660
pen move 250 660
pen up 250 550
wait 100
expect editor.selected is 1
# (the newest stroke is the highlighter's still)
expect editor.stroke_tip is 2
tap panel select.rotate-right
wait 100
expect editor.stroke_tip is 1
expect editor.page_sig_keep is kept
tap panel select.flip-h
wait 100
expect editor.sel_turn is flip-d
expect editor.stroke_tip is 3
tap panel select.flip-h
wait 100
expect editor.sel_turn is right
expect editor.page_sig_same is 1
tap panel select.flip-v
wait 100
expect editor.sel_turn is flip-a
expect editor.stroke_tip is 3
tap panel select.flip-v
wait 100
tap panel select.rotate-right
wait 100
expect editor.sel_turn is half
expect editor.stroke_tip is 0
tap panel select.rotate-right
wait 100
expect editor.stroke_tip is 1
tap panel select.rotate-right
wait 100
expect editor.sel_turn is none
expect editor.stroke_tip is 0
tap panel select.rotate-right
wait 100
expect editor.sel_turn is right
expect editor.stroke_tip is 1
expect editor.page_sig_same is 1
expect editor.live_matches_render is 1
shot 03-fountain
quit
