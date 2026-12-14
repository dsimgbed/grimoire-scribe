# rust-only
# settings: status_mode=1
# settings: link_on=1
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_STATE={state}
# Share opened while a paired computer watches through the link (grimoire-link/2, issue #475): Share shows Live view's
# card, and from then on Live view is Share's. Closed with its X, the card leaves Live view on, and the link's rule
# that ends its own Live view 8 s after its last viewer left no longer stops it (browsers watching through Share would
# have gone with it). Stop on the card then turns it off.
wait 300
link peer Lucía’s MacBook
link live
waitfor linkui.sheet is live
wait 1200
tap library linkui.allow
wait 300
link live
expect linkui.link.state is {"ok":true,"state":"starting"}
wait 500
link live
expect linkui.link.state is {"ok":true,"state":"on"}
wait 300
expect live.on is 1
tap library add
tap library add.share
wait 300
expect screen is share
expect live.pairing is 1
tap share done
wait 300
expect screen is library
# (the link's own rule would stop it 8 s after its last viewer left: the scenarios' computer opens no viewer)
wait 9000
expect live.on is 1
expect live.chip is 1814 4 42 42
expect linkui.link.watching is 1
tap library add
tap library add.share
wait 300
expect screen is share
tap share stop
wait 300
expect live.on is 0
expect live.chip is
expect linkui.link.watching is 0
quit
