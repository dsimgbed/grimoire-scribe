# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# settings: status_mode=1
# storage: 1
# Files' path bar on a 1404x1872 screen at 300 dpi in Spanish (#365), with the fit check on: the Show chip's "PDF,
# imágenes, fuentes", too long for a third of the bar upright, takes two lines at the small size in its chip (the
# path keeps its room), upright and sideways, before and after a tap on it.
wait 200
tap library app.files
wait 400
expect files.open is 1
tap library files.row.1
wait 300
expect files.place has /import
rotate 1
wait 200
rotate 0
wait 200
tap library files.show
wait 300
tap library files.show
wait 300
rotate 1
wait 200
rotate 0
wait 200
quit
