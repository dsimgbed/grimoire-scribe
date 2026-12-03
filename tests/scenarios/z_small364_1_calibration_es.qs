# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# env: TZ=UTC
# Calibration's notes in Spanish on a 1404x1872 screen (#364, from #360's problem 18): the one for a center that
# was off is wider than the screen at 44 px, and takes a smaller size rather than being cut (the run fails on a
# text cut short to fit). It and what to do sit under the top row's targets, clear of them.
clock 1795772460
wait 300
tap library settings
wait 200
tap library settings.cat.3
wait 150
tap library calibrate
wait 300
expect screen is calib
pentap 702 936
pentap 702 936
pentap 702 936
pentap 702 936
pentap 702 936
wait 50
shot 01-no-sense
pentap 168 225
pentap 1236 225
pentap 1236 1647
pentap 168 1647
pentap 1052 936
wait 50
expect display.dark.250.130.50.70 is 0
expect display.dark.250.230.50.70 is 0
expect display.dark.300.490.800.80 not 0
shot 02-off
pentap 168 225
pentap 1236 225
pentap 1236 1647
pentap 168 1647
pentap 702 936
wait 50
pen leave
shot 03-touch
quit
