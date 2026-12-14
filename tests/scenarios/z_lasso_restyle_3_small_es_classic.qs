# settings: status_mode=1
# settings: mirror_pdf=0
# settings: theme=classic
# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# Apply pen (issue #398) on a 1404 x 1872 screen, in Spanish and Classic, every text checked for fit: the bar's
# second row, Aplicar herramienta and the four turns, shares the bar's width in proportion to what each label
# needs, and none is cut short, upright or sideways. A ballpoint word restyled with the charcoal, one undo step,
# the page drawn live equal to a fresh drawing; sideways, restyled again with the pencil.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
expect size is 1404x1872
tap library add
wait 200
tap library add.new-notebook
wait 200
tap library create
wait 500
expect screen is editor
action tool:ballpoint
wait 100
pen line 200 600 600 600 40 0.6
pen line 200 700 600 760 40 0.6
pen leave
wait 100
expect editor.strokes is 2
expect editor.page_sig_keep is kept
action tool:charcoal
action select
wait 100
expect editor.select is armed
pen down 150 520
pen move 680 520
pen move 680 830
pen move 150 830
pen up 150 530
wait 100
expect editor.select is selected
expect editor.selected is 2
expect editor.sel_tools is ballpoint
expect editor.sel_restyle is 1
expect editor.sel_turns is rotate-left rotate-right flip-h flip-v
shot 01-selected
tap panel select.apply-pen
wait 100
expect editor.select is selected
expect editor.sel_tools is charcoal
expect editor.sel_restyle is 0
expect editor.undo_kind is lasso
expect editor.page_sig_same is 0
expect editor.live_matches_render is 1
shot 02-applied
# sideways: the bar's two rows again, Apply pen with the pencil
tap panel select.done
wait 100
rotate 1
wait 500
expect size is 1872x1404
action tool:pencil
action select
wait 100
pen down 400 350
pen move 1000 350
pen move 1000 700
pen move 400 700
pen up 400 360
wait 100
expect editor.selected is 2
expect editor.sel_restyle is 1
shot 03-sideways
tap panel select.apply-pen
wait 100
expect editor.sel_tools is pencil
expect editor.sel_restyle is 0
expect editor.live_matches_render is 1
shot 04-sideways-applied
quit
