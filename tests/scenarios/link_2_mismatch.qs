# rust-only
# settings: status_mode=1
# settings: link_on=1
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_STATE={state}
# The pairing card when the two sides do not agree (grimoire-link/2): a Confirm from the computer whose check fails
# ends the attempt as a mismatch, and nothing is paired; the card says so until it is closed, and stops taking
# requests. Confirm on the Kindle before the computer's leaves the card waiting for the computer; the computer's
# cancel then ends it. A card opened again starts a new attempt.
wait 300
tap library settings
wait 300
tap library link.pair
wait 500
link begin Guessing Laptop
wait 300
expect linkui.phase is comparing
link confirm wrong
wait 300
expect linkui.phase is failed.mismatch
expect linkui.number is
expect linkui.link.state is mac
expect linkui.link.peers is
shot 01-mismatch
tap library linkui.done
wait 300
expect linkui.sheet is none
# confirmed here first, then the computer cancels
tap library link.pair
wait 500
expect linkui.phase is waiting
link begin Desk Laptop
wait 1500
tap library linkui.confirm
wait 300
expect linkui.phase is confirmed
expect linkui.number not
shot 02-confirmed-here
link cancel
wait 300
expect linkui.phase is failed.computer
expect linkui.link.peers is
tap library linkui.done
wait 300
expect linkui.sheet is none
quit
