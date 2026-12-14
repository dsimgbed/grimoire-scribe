# rust-only
# settings: status_mode=1
# settings: link_on=1
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_SIM_DEVICE_NAME=Slate GRIMOIRE_STATE={state}
# Settings > Pair a computer (grimoire-link/2): a computer's begin is refused while no card is open; the card opens
# and waits, announced on the network; a begin shows the number beside the computer's name on the card, and nowhere
# else (no toast); Confirm takes input about 1 s after the number appears; Cancel closes it, the announcements stop,
# and a begin is refused again. A second card pairs: the computer confirms, then the Kindle, the card says which
# computer paired, Done closes it, and the computer is paired. The name the link announces is the device's own.
wait 300
expect linkui.link.name is Slate
link begin Early Laptop
expect linkui.link.begins is no-card
tap library settings
wait 300
expect library.sheet is settings
tap library link.pair
wait 500
expect linkui.sheet is card
expect linkui.phase is waiting
expect linkui.number is
expect linkui.link.announcing is 1
shot 01-waiting
link begin Lucía’s MacBook
wait 300
expect linkui.link.begins is no-card|ok
expect linkui.phase is comparing
expect linkui.link.announcing is 0
expect linkui.number not
expect linkui.ready is 0
expect linkui.text is Pair with Lucía’s MacBook? Confirm only if the computer shows the same number.
expect toast is
shot 02-number
tap library linkui.cancel
wait 300
expect linkui.sheet is none
expect library.sheet is settings
expect linkui.link.announcing is 0
link begin Late Laptop
expect linkui.link.begins is no-card|ok|no-card
# a pairing that goes through: the computer confirms, then the Kindle
tap library link.pair
wait 500
link begin Lucía’s MacBook
wait 300
expect linkui.phase is comparing
wait 1200
expect linkui.ready is 1
link confirm
wait 300
expect linkui.phase is comparing
tap library linkui.confirm
wait 300
expect linkui.phase is paired
expect linkui.text is Paired with Lucía’s MacBook.
expect linkui.number is
expect toast is
shot 03-paired
tap library linkui.done
wait 300
expect linkui.sheet is none
expect linkui.link.peers is Lucía’s MacBook
quit
