# settings: status_mode=1
# settings: mirror_pdf=0
# settings: eraser_mode=1
# settings: marker.size_max_mm=2.4000
# settings: marker.opacity_max=0.8000
# rust-only
# Apply pen (issue #398), upright, Gothic, 1860x2480: under a selection the bar's second row starts with Apply pen.
# A word written with the ballpoint and the pencil, a precise eraser's mark across its first stroke, a neighbour
# outside the lasso. With the marker the pen in use (its pen feel made its own: settings.ini's marker lines above),
# Apply pen gives the selected ink the marker's tool, tip and every field of its feel, keeping the points: one undo
# step, the selection on the restyled ink, the eraser's mark left as it is (it goes with the ink, as with a move),
# the page drawn live equal to a fresh drawing. The button is lit while a selected stroke would change and greyed
# once none would, and a tap on it greyed does nothing. Undo gives back the very page, redo the restyled one. The
# Ink pen restyles too (the fineliner's tip variant in the page file, editor.stroke_look `inkpen` in memory), and an
# exact-area lasso restyles only the ink inside it, the part outside left as it was.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
expect settings.marker.size_max_mm is 2.4000
action tool:ballpoint
# a neighbour first, then the word: a ballpoint line, the eraser's mark across it, a pencil loop
pen line 1100 700 1400 820 40 0.6
pen line 350 820 750 820 40 0.6
pen leave
eraser line 600 770 600 870 12
action tool:pencil
pen curve 450 700 40 60 0.6 3
pen leave
wait 100
expect editor.strokes is 4
expect editor.stroke_look is pencil
expect editor.page_sig_keep is kept
# the pen in use: the marker
action tool:marker
expect editor.tool is marker
action select
wait 100
expect editor.select is armed
pen down 280 580
pen move 500 570
pen move 820 580
pen move 830 750
pen move 820 900
pen move 500 910
pen move 280 900
pen move 270 750
pen up 275 600
wait 100
expect editor.select is selected
expect editor.selected is 2
expect editor.sel_tools is ballpoint pencil
expect editor.sel_restyle is 1
expect editor.sel_turns is rotate-left rotate-right flip-h flip-v
shot 01-selected
tap panel select.apply-pen
wait 100
expect editor.select is selected
expect editor.selected is 2
expect editor.sel_tools is marker
expect editor.sel_restyle is 0
# (the newest stroke is the restyled loop: the eraser's mark goes with the line, before the loop)
expect editor.stroke_look is marker
expect editor.stroke_settings is marker
# (the marker's current tip, real ink's since #388, a solid line with a slight pool since #432)
expect editor.stroke_tip is 1
# the eraser's mark where it was, and its copy with the restyled line
expect editor.strokes is 5
expect editor.undo_kind is lasso
expect editor.page_sig_same is 0
expect editor.live_matches_render is 1
expect editor.layers is ok
shot 02-restyled
# undo: the very page; redo: restyled again
tap panel select.done
wait 100
expect editor.select is off
pentap panel undo
wait 100
expect editor.page_sig_same is 1
expect editor.strokes is 4
expect editor.stroke_look is pencil
expect editor.redo_kind is lasso
expect editor.live_matches_render is 1
pentap panel redo
wait 100
expect editor.page_sig_same is 0
expect editor.stroke_look is marker
expect editor.live_matches_render is 1
expect editor.page_sig_keep is kept
# the word again, with the marker still the pen in use: nothing would change, Apply pen is greyed, a tap does nothing
action select
wait 100
pen down 280 580
pen move 500 570
pen move 820 580
pen move 830 750
pen move 820 900
pen move 500 910
pen move 280 900
pen move 270 750
pen up 275 600
wait 100
expect editor.selected is 2
expect editor.sel_tools is marker
expect editor.sel_restyle is 0
tap panel select.apply-pen
wait 100
expect editor.select is selected
expect editor.page_sig_same is 1
expect editor.strokes is 5
# the Ink pen
tap panel select.done
wait 100
action tool:inkpen
action select
wait 100
pen down 280 580
pen move 500 570
pen move 820 580
pen move 830 750
pen move 820 900
pen move 500 910
pen move 280 900
pen move 270 750
pen up 275 600
wait 100
expect editor.sel_restyle is 1
tap panel select.apply-pen
wait 100
expect editor.sel_tools is inkpen
expect editor.stroke_look is inkpen
expect editor.stroke_settings is inkpen
# (the Ink pen's current tip, the wet one since #388)
expect editor.stroke_tip is 1
expect editor.sel_restyle is 0
# (the line's erasing goes with it again: one more copy of the eraser's mark, the last one left behind)
expect editor.strokes is 6
expect editor.live_matches_render is 1
shot 03-ink-pen
# exact area: a lasso round the neighbour's left half restyles that half alone, the right half left as it was
tap panel select.done
wait 100
action tool:charcoal
action select-exact
wait 100
expect editor.select is armed
expect editor.sel_exact is 1
expect editor.page_sig_keep is kept
pen down 1050 620
pen move 1250 620
pen move 1250 900
pen move 1050 900
pen up 1050 640
wait 100
expect editor.select is selected
expect editor.selected is 1
expect editor.sel_cut is 1
expect editor.sel_tools is ballpoint
expect editor.sel_restyle is 1
tap panel select.apply-pen
wait 100
expect editor.select is selected
expect editor.sel_tools is charcoal
expect editor.sel_restyle is 0
expect editor.stroke_look is charcoal
# (the neighbour cut in two: the part outside where the neighbour was, the inside part restyled at the end)
expect editor.strokes is 7
expect editor.live_matches_render is 1
shot 04-exact
pentap panel undo
wait 100
expect editor.page_sig_same is 1
expect editor.strokes is 6
expect editor.live_matches_render is 1
quit
