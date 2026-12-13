# rust-only
# settings: status_mode=1
# settings: link_on=1
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_STATE={state}
# A paired computer's PDF offer (grimoire-link/2): the Kindle asks before any of it is sent. The question never comes
# up under a contact (a pen held on the screen) and only after a quiet moment: "COMPUTER wants to send "NAME". Import
# it?" with its size, Import and Decline, which take input about 1 s after it appears. Import says yes to the link;
# Decline says no and the toast says it was not imported. Three declines within 10 minutes make that computer's
# offers busy, with no question.
wait 300
link peer Lucía’s MacBook
pen down 900 1500 0.5
link pdf 4096 2027 Planner.pdf
expect linkui.link.state has "state":"asking"
wait 2500
expect linkui.sheet is none
pen up 900 1500
wait 300
expect linkui.sheet is none
waitfor linkui.sheet is pdf
expect linkui.ask is Lucía’s MacBook wants to send "2027 Planner.pdf". Import it?
expect linkui.ready is 0
shot 01-question
wait 1200
expect linkui.ready is 1
tap library linkui.import
wait 300
expect linkui.sheet is none
expect linkui.link.answers is pdf yes
# (the computer cancels the accepted offer; the next comes 5 s after it ended)
link pdf cancel
expect linkui.link.state is {"ok":true,"state":"cancelled"}
wait 5500
link pdf 900000 Big Atlas.pdf
waitfor linkui.sheet is pdf
wait 1200
tap library linkui.pdf.no
wait 300
expect linkui.sheet is none
expect toast is Not imported.
expect linkui.link.answers is pdf yes|pdf no
wait 5500
link pdf 4096 Second.pdf
waitfor linkui.sheet is pdf
wait 1200
tap library linkui.pdf.no
wait 5500
link pdf 4096 Third.pdf
waitfor linkui.sheet is pdf
wait 1200
tap library linkui.pdf.no
wait 5500
link pdf 4096 Fourth.pdf
expect linkui.link.state is {"ok":false,"error":"busy"}
wait 2000
expect linkui.sheet is none
quit
