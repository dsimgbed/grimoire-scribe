# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# settings: status_mode=1
# Screen titles on a 1404x1872 screen at 300 dpi (#365): a Gothic title too long for its room takes the
# blackletter's smaller step before it is cut short (gui_page_title), so New notebook > From a file...'s "Import a
# PDF or pictures" and Settings > System > Darker lines in imported PDFs show whole upright (78 px, the step under
# 112), and at full size sideways. A title that fits keeps its size (Settings' own, Ink edges).
wait 200
tap library add
wait 100
tap library add.new-notebook
wait 200
tap library new.file
wait 200
expect files.open is 1
expect library.title is whole
expect library.title.px is 78
rotate 1
wait 200
expect library.title is whole
expect library.title.px is 112
rotate 0
wait 200
tap library files.back
wait 100
expect files.open is 0
tap library done
wait 100
tap library settings
wait 100
tap library settings.cat.5
wait 50
expect library.title is whole
expect library.title.px is 112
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
tap library darker-lines.back
wait 50
tap library settings.cat.3
wait 50
tap library ink-edges
wait 100
expect library.title is whole
expect library.title.px is 112
quit
