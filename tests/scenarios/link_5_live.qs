# rust-only
# settings: status_mode=1
# settings: link_on=1
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_STATE={state}
# A paired computer asks to watch the screen (grimoire-link/2): every time, the Kindle asks "COMPUTER wants to watch
# this screen", watch only, with Allow and Don't allow, which take input about 1 s after it appears. Don't allow is
# taken once; Allow starts Live view, the computer takes its token, and Live view's chip shows in the top right
# corner as for a browser, with nothing else drawn. Stop on Share's Live view card ends the link's watch at once:
# Live view goes off, the computer no longer watches, nothing starts it again, the computer's next start is told
# declined once, and the one after asks again. A question with no answer goes after 30 s.
wait 300
link peer Lucía’s MacBook
link live
expect linkui.link.state is {"ok":true,"state":"asking"}
waitfor linkui.sheet is live
expect linkui.ask is Lucía’s MacBook wants to watch this screen
expect linkui.ready is 0
shot 01-question
wait 1200
tap library linkui.live.no
wait 300
expect linkui.sheet is none
expect linkui.link.answers is live no
link live
expect linkui.link.state is {"ok":false,"error":"declined"}
link live
waitfor linkui.sheet is live
wait 1200
tap library linkui.allow
wait 300
expect linkui.sheet is none
expect linkui.link.answers is live no|live yes
link live
expect linkui.link.state is {"ok":true,"state":"starting"}
wait 500
link live
expect linkui.link.state is {"ok":true,"state":"on"}
wait 300
expect linkui.link.watching is 1
expect live.on is 1
expect live.chip is 1814 4 42 42
expect linkui.sheet is none
expect screen is library
shot 02-watching
# Share opens Live view's card while Live view is on: its Stop ends the link's watch
tap library add
tap library add.share
wait 300
expect screen is share
expect live.pairing is 1
tap share stop
wait 300
expect screen is library
expect live.on is 0
expect live.chip is
expect linkui.link.watching is 0
expect toast is Live view ended.
# nothing starts it again by itself
wait 1500
expect live.on is 0
expect linkui.sheet is none
# the next start is told declined, once (no question at once after Stop); the one after asks again; no answer: the
# question goes 30 s after it appeared
link live
expect linkui.link.state is {"ok":false,"error":"declined"}
wait 300
expect linkui.sheet is none
link live
expect linkui.link.state is {"ok":true,"state":"asking"}
waitfor linkui.sheet is live
expect linkui.ask is Lucía’s MacBook wants to watch this screen
wait 30500
expect linkui.sheet is none
expect live.on is 0
link live
expect linkui.link.state is {"ok":false,"error":"expired"}
quit
