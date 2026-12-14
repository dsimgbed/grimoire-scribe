# rust-only
# root: z_bar_0_make
# settings: mirror_pdf=0
# A turned selection takes its link along (issue #375): ink in page 1's first link area (to page 3), lassoed with
# its link, turned a quarter: the link area turns with the ink about the middle of the selection's box (its width
# and height traded, the same link and target, in the same undo step), and four quarter turns put it back where it
# was with the very page. Undo takes the turn and the area's move back together, redo does both again.
wait 300
tap library card.1
wait 300
expect editor.page is 1
expect editor.links is 3 3
pentap panel tool-picker
pentap 872 561
wait 100
expect editor.tool is ballpoint
pen line 400 1100 800 1120 30 0.6
wait 100
expect editor.strokes is 1
expect editor.page_sig_keep is kept
tap panel tool-picker
tap panel picker.select
wait 100
pen down 250 950
pen move 600 940
pen move 950 950
pen move 960 1100
pen move 950 1250
pen move 600 1260
pen move 250 1250
pen move 240 1100
pen up 250 960
wait 100
expect editor.select is selected
expect editor.selected is 1
expect editor.sel_links is 1
expect editor.sel_box is 300 1000 600 200
expect editor.page_links has p3@300,1000,600,200
tap panel select.rotate-right
wait 100
expect editor.sel_turn is right
expect editor.sel_links is 1
expect editor.sel_box is 500 800 200 600
expect editor.page_links has p3@500,800,200,600
expect editor.links is 3 3
expect editor.undo_kind is lasso
expect editor.live_matches_render is 1
shot 01-turned-with-link
tap panel select.rotate-right
wait 100
expect editor.page_links has p3@300,1000,600,200
tap panel select.rotate-right
wait 100
expect editor.page_links has p3@500,800,200,600
tap panel select.rotate-right
wait 100
expect editor.sel_turn is none
expect editor.page_links has p3@300,1000,600,200
expect editor.page_sig_same is 1
tap panel select.flip-h
wait 100
expect editor.page_links has p3@300,1000,600,200
expect editor.page_sig_same is 0
tap panel select.rotate-left
wait 100
expect editor.page_links has p3@500,800,200,600
# undo: the turn and the area back together; redo: both again
tap panel select.done
wait 100
pentap panel undo
wait 100
expect editor.page_links has p3@300,1000,600,200
expect editor.links is 3 3
pentap panel redo
wait 100
expect editor.page_links has p3@500,800,200,600
expect editor.live_matches_render is 1
quit
