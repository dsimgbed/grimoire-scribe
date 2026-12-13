# rust-only
# settings: status_mode=1
# settings: link_on=1
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_STATE={state}
# A paired computer that asks to watch again after every Don't allow (grimoire-link/2): its question closes Settings >
# Paired computers each time, but after 3 noes within 10 minutes its asks answer busy for 10 minutes with no question,
# so the list stays open and the computer can be forgotten.
wait 300
link peer Lucía’s MacBook
tap library settings
wait 300
tap library link.peers
wait 500
link live
waitfor linkui.sheet is live
wait 1200
tap library linkui.live.no
wait 300
link live
expect linkui.link.state is {"ok":false,"error":"declined"}
tap library link.peers
wait 500
link live
waitfor linkui.sheet is live
wait 1200
tap library linkui.live.no
wait 300
link live
expect linkui.link.state is {"ok":false,"error":"declined"}
tap library link.peers
wait 500
link live
waitfor linkui.sheet is live
wait 1200
tap library linkui.live.no
wait 300
link live
expect linkui.link.state is {"ok":false,"error":"declined"}
expect linkui.link.answers is live no|live no|live no
tap library link.peers
wait 500
expect linkui.sheet is peers
# (no question now: the list stays open)
link live
expect linkui.link.state is {"ok":false,"error":"busy"}
wait 1500
expect linkui.sheet is peers
shot 01-list-stays
tap library linkui.forget.0
wait 300
expect toast is Forgot Lucía’s MacBook.
expect linkui.link.peers is
quit
