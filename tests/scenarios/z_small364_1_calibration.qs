# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: TZ=UTC
# Calibration on a 1404x1872 screen (#364, #360's problem 8). Upright, the top row's targets reach into the
# band of what to do and of the note under it, so both go under that row, for every target of the step:
# nothing of the text is drawn beside the first target, where it was, and it shows under the row. Sideways the
# bars are shorter, so that they end above the lower targets' crosses and the check's three above the screen's
# foot: the skip takes the pen and the check's Cancel, the third bar, a finger (it was off the screen).
clock 1795772460
wait 300
tap library settings
wait 200
tap library settings.cat.3
wait 150
tap library calibrate
wait 300
expect screen is calib
# (the text's row right of the first target's ring, and the note's row: paper; the text under the row)
expect display.dark.250.130.50.70 is 0
expect display.dark.250.230.50.70 is 0
expect display.dark.300.390.800.80 not 0
shot 01-pen
# Taps that make no sense, then the corners with the center 350 px off: the note shows, under the row too.
pentap 702 936
pentap 702 936
pentap 702 936
pentap 702 936
pentap 702 936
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
# The pen's five, then touch's first target: its text in the same place, with "Pen done." under it.
pentap 168 225
pentap 1236 225
pentap 1236 1647
pentap 168 1647
pentap 702 936
wait 50
pen leave
expect display.dark.250.130.50.70 is 0
expect display.dark.250.230.50.70 is 0
expect display.dark.300.390.800.80 not 0
shot 03-touch
# Skip touch (the pen), and leave the check by its Cancel (a finger): upright the bars are as before.
pentap 702 1481
wait 50
pen leave
shot 04-check
tap 702 1681
wait 300
expect screen is library
# Sideways: the pen's five, the skip, the check's Cancel at its new place.
rotate 1
wait 300
tap library calibrate
wait 300
expect screen is calib
shot 05-pen-sideways
pentap 225 168
pentap 1647 168
pentap 1647 1236
pentap 225 1236
pentap 936 702
wait 50
pen leave
expect screen is calib
pentap 936 1152
wait 50
pen leave
shot 06-check-sideways
tap 936 1289
wait 300
expect screen is library
quit
