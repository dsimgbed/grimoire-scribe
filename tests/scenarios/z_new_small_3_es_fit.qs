# settings: status_mode=1
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# The paper pickers on a 1404 x 1872 screen in Spanish with the fit check (a run that cuts a text short or breaks a
# word fails), upright and sideways (#361): New notebook, the Templates sheet over it, the editor's Paper sheet and
# its Templates sheet (no templates: the From a file... and From a notebook... tiles). A label wider than its tile
# whose words two lines of the tile would break (Pentagramas, Cuadriculado) takes the tile and the gap beside it;
# sideways the tiles keep room for their labels (New notebook's name rows beside them, wider gaps).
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
