# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=pl
# env: GRIMOIRE_CHECK_FIT=1
# settings: status_mode=1
# A gesture's record card on a 1404x1872 screen at 300 dpi in Polish (#365), with the fit check on: its four buttons,
# a quarter each where every label fits, take each the width its label needs and share the rest where "Spróbuj
# ponownie" (Try again) would be cut in its quarter; each still takes its tap. Upright and sideways.
wait 200
tap library settings
wait 50
tap library settings.cat.4
wait 50
tap library gestures
wait 50
tap library gestures.group.editing
wait 50
tap library gestures.row.1
wait 100
expect library.record is wait
rotate 1
wait 200
rotate 0
wait 200
tapn 2 700 1000
expect library.record is pattern touch.2.tap
tap library record.retry
wait 100
expect library.record is wait
tap library record.cancel
wait 100
expect library.record is 0
quit
