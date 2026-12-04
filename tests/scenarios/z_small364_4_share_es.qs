# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# env: GRIMOIRE_SIM_ADDRS=wlan0=192.168.100.200,usb0=192.168.15.244
# env: TZ=UTC
# Share on a 1404x1872 screen in Spanish (#364, #360's problem 7 and 18's Spanish caption): sideways the column beside the code is
# too narrow for the address at its size (its port was cut off) and for the caption, so the address takes a
# smaller size, down to the title's, and the caption the small size, then two lines; upright the Spanish caption takes a smaller size.
# Nothing is cut (the run fails on a text cut short to fit), upright and sideways, on Share and on Live view's card.
clock 1795772460
wait 300
tap library add
wait 300
tap library add.share
wait 600
expect screen is share
shot 01-share
rotate 1
wait 400
shot 02-share-sideways
tap share live
wait 400
expect live.on is 1
shot 03-live-sideways
rotate 0
wait 400
shot 04-live
tap share stop
wait 300
quit
