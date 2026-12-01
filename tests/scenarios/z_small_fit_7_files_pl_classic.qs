# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=pl
# env: GRIMOIRE_CHECK_FIT=1
# settings: status_mode=1
# settings: theme=classic
# storage: 1
# z_small_fit_6_files_es in Polish and Classic (#365): "PDF-y, obrazy, czcionki" takes two lines in its chip.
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
