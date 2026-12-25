# Corner and edge gestures (fork: Edge gestures) on the page, with the map in tests/fixtures/edge-gestures:
# a tap at the bottom-right corner, a swipe down the left strip, a hold at the top-right corner; an
# ordinary page turn and one that starts in a strip are left alone, and the pen near, the Links bar,
# and the gestures switch off each leave a corner tap to the page.
# copy: tests/fixtures/edge-gestures .
# settings: status_mode=1
# rust-only
# settings: mirror_pdf=0
# settings: gesture_new_page=0
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
pentap panel next
wait 100
pentap panel next
wait 100
pentap panel previous
wait 100
pentap panel previous
wait 100
expect editor.pages is 3
expect editor.page is 1
pen leave
# the pen window: contact-level touch after the pen waits it out
wait 1100
expect edge.writable is 1
expect edge.fired is 0
expect edge.last is
# a tap in the bottom-right corner turns to the next page
touch down 1830 2450
wait 60
touch up 1830 2450
wait 200
expect editor.page is 2
expect edge.last is tap-bottom-right
expect edge.fired is 1
expect edge.following is 0
# a swipe down the left strip goes to the last page
drag touch 40 900 40 1500 8
wait 300
expect editor.page is 3
expect edge.last is left-down
expect edge.fired is 2
# an ordinary page turn in mid-page is the page's, as before (right flick: previous)
fpath 500 1200 1400 1180 250
wait 400
expect editor.page is 2
expect edge.last is left-down
expect edge.fired is 2
# a flick along the bottom strip in the direction nothing is bound to (leftwards: bottom-left is unassigned,
# bottom-right is first-page) turns the page as it did, and fires no slot
fpath 1400 2440 500 2440 250
wait 400
expect editor.page is 3
expect edge.fired is 2
expect edge.last is left-down
fpath 500 1200 1400 1180 250
wait 400
expect editor.page is 2
expect edge.fired is 2
# (the page turns' toasts go first)
wait 1300
expect toast is
# a hold in the top-right corner fires at 450 ms, once; the lift adds nothing
touch down 1830 130
wait 500
expect edge.last is hold-top-right
expect edge.fired is 3
expect editor.modal is pages
# the Pages view took the whole screen: no toast over it
expect toast is
touch up 1830 130
wait 150
expect edge.fired is 3
expect editor.modal is pages
action pages
wait 300
expect editor.modal is none
# the pen near: the corner tap is not ours
pentap 900 1200
touch down 1830 2450
wait 60
touch up 1830 2450
wait 200
expect edge.fired is 3
expect editor.page is 2
pen leave
wait 1100
# the Links bar up: a corner tap is not the slot's (the bar stays up, and the page does not turn)
action links
wait 200
expect editor.bar is open
touch down 1830 2450
wait 60
touch up 1830 2450
wait 300
expect edge.fired is 3
expect editor.page is 2
expect editor.bar is open
action links
wait 200
expect editor.bar is 0
# the gestures switch off: no corner works
action gestures
wait 1800
touch down 1830 2450
wait 60
touch up 1830 2450
wait 200
expect edge.fired is 3
expect editor.page is 2
action gestures
wait 1800
# and back on: the corner works again (previous-page at the bottom left)
touch down 30 2450
wait 60
touch up 30 2450
wait 200
expect editor.page is 1
expect edge.fired is 4
expect edge.last is tap-bottom-left
# a sleep in the middle of a corner hold: the hold is not carried over to the wake (nothing fires, no Pages view)
touch down 1830 130
wait 100
sleep
touch up
wake
wait 800
expect edge.fired is 4
expect editor.modal is none
expect edge.following is 0
# "edge wins": a rightward flick along the bottom strip is bottom-right's (first-page), not the page's own
# previous-page turn (from page 3 the two differ: page 1 against page 2)
touch down 1830 2450
wait 60
touch up 1830 2450
wait 200
touch down 1830 2450
wait 60
touch up 1830 2450
wait 200
expect editor.page is 3
expect edge.fired is 6
wait 1300
fpath 500 2440 1400 2440 250
wait 400
expect editor.page is 1
expect edge.last is bottom-right
expect edge.fired is 7
shot zz_edge_1_after
