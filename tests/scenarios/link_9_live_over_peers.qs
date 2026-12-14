# rust-only
# settings: status_mode=1
# settings: link_on=1
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_STATE={state}
# A paired computer asks to watch while Settings > Paired computers is open (grimoire-link/2): the question does not
# wait behind the list, unseen until the computer stops asking. The list closes and the question comes up in its
# place, with its buttons ready about 1 s after it appears. Behind Forget all's question it waits until that is
# answered, then comes up over the list again.
wait 300
link peer Lucía’s MacBook
tap library settings
wait 300
tap library link.peers
wait 500
expect linkui.sheet is peers
link live
expect linkui.link.state is {"ok":true,"state":"asking"}
waitfor linkui.sheet is live
expect linkui.ask is Lucía’s MacBook wants to watch this screen
expect linkui.ready is 0
shot 01-over-the-list
wait 1200
expect linkui.ready is 1
tap library linkui.live.no
wait 300
expect linkui.sheet is none
expect linkui.link.answers is live no
expect library.sheet is settings
link live
expect linkui.link.state is {"ok":false,"error":"declined"}
# behind Forget all's question it waits for the answer
tap library link.peers
wait 500
tap library linkui.forget-all
wait 500
expect linkui.sheet is forget-all
link live
expect linkui.link.state is {"ok":true,"state":"asking"}
wait 1000
expect linkui.sheet is forget-all
tap library linkui.forget-all.no
wait 300
waitfor linkui.sheet is live
wait 1200
tap library linkui.allow
wait 300
expect linkui.sheet is none
expect linkui.link.answers is live no|live yes
quit
