# rust-only
# generate: tests/nav_history_fixture.py
# env: GRIMOIRE_CHECK_FIT=1
# Links bar Back and Forward chips: labels from reading history, Forward chip
# jumps without preview (both cross-notebook and same-notebook), Back chip
# previews within the same notebook (committing moves the history cursor) and
# returns across notebooks directly.
wait 300
tap library notebook.A
expect editor.notebook_id is A
expect editor.page is 1
expect editor.nav_history is 1 0 A 1

# Follow A p1 -> B p1
pen leave
wait 1100
tap 500 600
expect editor.notebook_id is B
expect editor.page is 1
expect editor.nav_history is 2 1 B 1

# Follow footnote link B p1 -> B p9
pen leave
wait 1100
tap 500 600
expect editor.notebook_id is B
expect editor.page is 9
expect editor.nav_history is 3 2 B 9

# Follow link B p9 -> C p1
pen leave
wait 1100
tap 500 600
expect editor.notebook_id is C
expect editor.page is 1
expect editor.nav_history is 4 3 C 1

# Go back once to B p9 so both Back (Page 1) and Forward (Book C / Page 1) exist
action go-back
expect editor.notebook_id is B
expect editor.page is 9
expect editor.nav_history is 4 2 B 9
expect editor.bar_back is
expect editor.bar_forward is

# Open the Links bar: both Back and Forward chips show
swipe 2 930 1300 0 -400
wait 300
expect editor.bar is open
expect editor.bar_back is Back to Page 1
expect editor.bar_forward is Forward to Book C / Page 1
shot bar_back_forward

# Tap Forward chip (cross-notebook, no preview) -> C p1
tap panel bar.forward
wait 300
expect editor.bar is 0
expect editor.notebook_id is C
expect editor.page is 1
expect editor.nav_history is 4 3 C 1

# Reopen bar on C p1: Back to Book B / Page 9, no Forward chip; tap Back -> B p9 directly
swipe 2 930 1300 0 -400
wait 300
expect editor.bar is open
expect editor.bar_back is Back to Book B / Page 9
expect editor.bar_forward is
tap panel bar.back
wait 300
expect editor.bar is 0
expect editor.notebook_id is B
expect editor.page is 9
expect editor.nav_history is 4 2 B 9

# Reopen bar on B p9: tap Back chip (same notebook) -> peeks Page 1; commit moves cursor to 1
swipe 2 930 1300 0 -400
wait 300
expect editor.bar is open
tap panel bar.back
wait 300
expect editor.bar is peek
expect editor.bar.peek is 1
expect editor.page is 9
expect editor.nav_history is 4 2 B 9
expect editor.bar_back is ‹ Page 9
expect editor.bar_forward is
tap 600 1100
wait 300
expect editor.bar is 0
expect editor.notebook_id is B
expect editor.page is 1
expect editor.nav_history is 4 1 B 1

# Reopen bar on B p1: same-notebook Forward chip jumps directly to B p9 (no preview)
swipe 2 930 1300 0 -400
wait 300
expect editor.bar is open
expect editor.bar_back is Back to Book A / Page 1
expect editor.bar_forward is Forward to Page 9
tap panel bar.forward
wait 300
expect editor.bar is 0
expect editor.notebook_id is B
expect editor.page is 9
expect editor.nav_history is 4 2 B 9

# Go back to B p1, then use the bar's Back chip to return to A p1
action go-back
expect editor.notebook_id is B
expect editor.page is 1
expect editor.nav_history is 4 1 B 1
swipe 2 930 1300 0 -400
wait 300
expect editor.bar is open
tap panel bar.back
wait 300
expect editor.bar is 0
expect editor.notebook_id is A
expect editor.page is 1
expect editor.nav_history is 4 0 A 1
quit
