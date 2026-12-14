# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# env: GRIMOIRE_SIM_SIZE=1986x2648
# Turning a lasso selection on the Scribe 3's and the Colorsoft's 1986 x 2648 screen (issue #375), Gothic, upright
# and sideways: the bar's second row under the first, a flip and a quarter turn about the middle of the box, four
# quarter turns giving back the very page, one undo step each.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
expect size is 1986x2648
tap library add
wait 200
tap library add.new-notebook
wait 200
tap library create
wait 500
expect screen is editor
action tool:ballpoint
wait 100
pen curve 500 800 45 60 0.6 3
pen line 400 930 820 930 40 0.6
pen leave
wait 100
expect editor.strokes is 2
expect editor.page_sig_keep is kept
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
pen down 320 680
pen move 900 680
pen move 900 1000
pen move 320 1000
pen up 320 690
wait 100
expect editor.select is selected
expect editor.selected is 2
expect editor.sel_box is 395 750 515 186
expect editor.sel_turns is rotate-left rotate-right flip-h flip-v
tap panel select.flip-v
wait 100
expect editor.sel_turn is flip-v
expect editor.sel_box is 395 750 515 186
expect editor.live_matches_render is 1
shot 01-flipped
tap panel select.rotate-right
wait 100
expect editor.sel_turn is flip-d
expect editor.sel_box is 559 585 186 515
tap panel select.rotate-right
wait 100
tap panel select.rotate-right
wait 100
tap panel select.rotate-right
wait 100
expect editor.sel_turn is flip-v
tap panel select.flip-v
wait 100
expect editor.sel_turn is none
expect editor.sel_box is 395 750 515 186
expect editor.page_sig_same is 1
# sideways
tap panel select.done
wait 100
rotate 1
wait 500
expect size is 2648x1986
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
pen down 840 520
pen move 1300 520
pen move 1300 740
pen move 840 740
pen up 840 530
wait 100
expect editor.selected is 2
expect editor.sel_turns is rotate-left rotate-right flip-h flip-v
tap panel select.rotate-right
wait 100
expect editor.sel_turn is right
expect editor.undo_kind is lasso
expect editor.live_matches_render is 1
shot 02-sideways-right
tap panel select.done
wait 100
pentap panel undo
wait 100
expect editor.page_sig_same is 1
quit
