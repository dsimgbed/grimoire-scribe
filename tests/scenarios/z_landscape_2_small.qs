# env: GRIMOIRE_SIM_SIZE=1404x1872
# Landscape notebooks (#357) on a 1404 x 1872 screen: New notebook's Landscape sits under Rename upright, and in the
# column beside the paper tiles sideways (#361's layout), clear of the buttons' row either way; the notebook it makes
# is 1872x1404 and fills the screen held sideways.
# rust-only
wait 300
expect size is 1404x1872
tap library add
tap library add.new-notebook
wait 200
expect library.sheet is new
expect library.ui_has.new.landscape is 1
tap library new.landscape
wait 100
expect library.landscape is 1
shot 01-upright
tap library done
wait 200
expect library.sheet is none
rotate 1
wait 400
expect size is 1872x1404
tap library add
tap library add.new-notebook
wait 200
expect library.sheet is new
expect library.landscape is 0
tap library new.landscape
wait 100
expect library.landscape is 1
shot 02-sideways
tap library create
wait 400
expect screen is editor
expect editor.page_size is 1872x1404
expect editor.zoom is 1.00
