# rust-only
# settings: status_mode=1
# settings: link_on=1
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_STATE={state}
# A paired computer's ask to watch while the user keeps writing (grimoire-link/2): it comes up at the next lift of the
# pen, never under it: the stroke being drawn is kept whole. A PDF's question waits for a quiet moment however long
# the writing goes on.
wait 300
link peer Lucía’s MacBook
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
pen down 400 900 0.5
pen move 500 900 0.5
wait 300
link live
wait 300
pen move 600 900 0.5
wait 1000
# (asked while the pen is down: never under a contact)
expect linkui.sheet is none
pen up 600 900
wait 300
# (at the lift)
expect linkui.sheet is live
expect linkui.ask is Lucía’s MacBook wants to watch this screen
expect editor.strokes is 1
wait 1200
tap library linkui.live.no
wait 300
expect linkui.sheet is none
expect linkui.link.answers is live no
# a PDF while the user writes on: no sheet at any lift, however long, until a quiet moment
link pdf 4096 Planner.pdf
pen line 400 1500 700 1500 10 0.5 0.5
wait 500
pen line 400 1600 700 1600 10 0.5 0.5
wait 500
pen line 400 1700 700 1700 10 0.5 0.5
wait 500
pen line 400 1800 700 1800 10 0.5 0.5
wait 500
pen line 400 1900 700 1900 10 0.5 0.5
wait 500
pen line 400 2000 700 2000 10 0.5 0.5
wait 500
pen line 400 2100 700 2100 10 0.5 0.5
wait 500
pen line 400 2200 700 2200 10 0.5 0.5
wait 500
expect linkui.sheet is none
waitfor linkui.sheet is pdf
expect editor.strokes is 9
quit
