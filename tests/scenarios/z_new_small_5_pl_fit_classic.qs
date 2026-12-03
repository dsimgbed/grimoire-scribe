# settings: status_mode=1
# settings: status_size=2
# settings: theme=classic
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=pl
# env: GRIMOIRE_CHECK_FIT=1
# z_new_small_3_es_fit in Polish, in Classic, with the large status bar, whose cards start lower (#361).
# rust-only
wait 300
tap library add
tap library add.new-notebook
wait 200
expect library.sheet is new
tap library paper.more
wait 200
expect library.sheet is templates
tap library templates.back
wait 200
tap library done
wait 200
rotate 1
wait 300
tap library add
tap library add.new-notebook
wait 200
expect library.sheet is new
tap library paper.more
wait 200
expect library.sheet is templates
tap library templates.back
wait 200
tap library done
wait 200
rotate 0
wait 300
tap library add
tap library add.new-notebook
wait 200
tap library create
wait 400
expect screen is editor
pentap panel paper
wait 200
expect editor.modal is paper
pentap panel paper.more
wait 200
expect editor.modal is templates
pentap panel templates.back
wait 200
pentap panel paper.cancel
wait 200
pen leave
rotate 1
wait 400
pentap panel paper
wait 200
expect editor.modal is paper
pentap panel paper.more
wait 200
expect editor.modal is templates
pentap panel templates.back
wait 200
pentap panel paper.cancel
wait 200
pen leave
