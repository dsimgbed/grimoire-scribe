# settings: status_mode=1
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# Gray ink (2.4, #418) on a 1404 x 1872 screen in Spanish, every text checked for fit (y_all_screens visits the list
# in every language at the Scribe's size): Settings > Pen with the row at each setting beside Ink edges', and the
# row's list, upright and sideways. The row starts at Dots, the default (no gray_ink line), and is left there.
# rust-only
wait 3600
tap library settings
wait 100
tap library settings.cat.3
wait 100
expect library.ui_has.ink-edges is 1
expect library.ui_has.gray-ink is 1
expect settings.gray_ink is dots
shot 01-row-dots
tap library gray-ink
wait 100
expect library.sheet is gray-ink
expect library.title is whole
shot 02-list
tap library gray-ink.0
wait 100
expect library.sheet is settings
expect settings.gray_ink is smooth
expect gray_ink is smooth
shot 03-row-smooth
rotate 1
wait 400
shot 04-row-sideways
tap library gray-ink
wait 100
expect library.sheet is gray-ink
expect library.title is whole
shot 05-list-sideways
tap library gray-ink.1
wait 100
expect settings.gray_ink is dots
expect gray_ink is dots
rotate 0
wait 400
tap library done
wait 100
quit
