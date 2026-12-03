# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=ja
# settings: status_mode=1
# z_small_fit_2_titles in Japanese (#365): Darker lines in imported PDFs' title takes the blackletter's smaller step
# upright on a 1404x1872 screen and shows whole; the import picker's fits at full size.
wait 200
tap library add
wait 100
tap library add.new-notebook
wait 200
tap library new.file
wait 200
expect files.open is 1
expect library.title is whole
expect library.title.px is 112
tap library files.back
wait 100
tap library done
wait 100
tap library settings
wait 100
tap library settings.cat.5
wait 50
tap library darker-lines
wait 100
expect library.title is whole
expect library.title.px is 78
rotate 1
wait 200
expect library.title is whole
expect library.title.px is 112
rotate 0
wait 200
quit
