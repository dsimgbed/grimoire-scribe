# rust-only
# generate: tests/nav_history_fixture.py
# env: GRIMOIRE_CHECK_FIT=1
# Back and Forward through the reading history: A1 -> B1 -> B9 (footnote) -> C1,
# Back x3, Forward x3, browser truncation on a Library open, page turn preserved
# on Back/Forward, and pruning a deleted page.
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

# Back x3: C1 -> B9 -> B1 -> A1, then toast
action go-back
expect editor.notebook_id is B
expect editor.page is 9
expect editor.nav_history is 4 2 B 9

action go-back
expect editor.notebook_id is B
expect editor.page is 1
expect editor.nav_history is 4 1 B 1

action go-back
expect editor.notebook_id is A
expect editor.page is 1
expect editor.nav_history is 4 0 A 1

action go-back
expect toast is Nothing to go back to.
expect editor.notebook_id is A
expect editor.page is 1
expect editor.nav_history is 4 0 A 1

# Forward x3: A1 -> B1 -> B9 -> C1 (exercise both action go-forward and key.f = evdev 33)
action go-forward
expect editor.notebook_id is B
expect editor.page is 1
expect editor.nav_history is 4 1 B 1

key 33 0
expect editor.notebook_id is B
expect editor.page is 9
expect editor.nav_history is 4 2 B 9

action go-forward
expect editor.notebook_id is C
expect editor.page is 1
expect editor.nav_history is 4 3 C 1

action go-forward
expect toast is Nothing to go forward to.
expect editor.notebook_id is C
expect editor.page is 1
expect editor.nav_history is 4 3 C 1

# Back x2 to B1 (cursor 1), then open C from the Library: browser rule drops B9 and old C1
action go-back
action go-back
expect editor.notebook_id is B
expect editor.page is 1
expect editor.nav_history is 4 1 B 1

tap panel library
wait 200
tap library notebook.C
expect editor.notebook_id is C
expect editor.page is 1
expect editor.nav_history is 3 2 C 1

# In C, turn a page by hand to C p2; Back -> B1; Forward -> C p2 (where it was left)
pentap panel next
expect editor.page is 2
action go-back
expect editor.notebook_id is B
expect editor.page is 1
expect editor.nav_history is 3 1 B 1

action go-forward
expect editor.notebook_id is C
expect editor.page is 2
expect editor.nav_history is 3 2 C 2

# Deleted page pruning: jump C2 -> C3 -> C1 via Pages view, delete C3, Back from C1 skips C3 and lands on C2
tap panel pages
waitbg
tap panel pages.page.3
tap panel pages.page.3
wait 200
expect editor.page is 3
expect editor.nav_history is 4 3 C 3

tap panel pages
waitbg
tap panel pages.page.1
tap panel pages.page.1
wait 200
expect editor.page is 1
expect editor.nav_history is 5 4 C 1

tap panel pages
waitbg
touch down 1542 551
wait 700
touch up 1542 551
expect editor.pages.context is 3
tap panel pages.delete
wait 400
expect editor.pages is 2
action close-menu
expect editor.modal is none
expect editor.page is 1

action go-back
expect editor.notebook_id is C
expect editor.page is 2
expect editor.nav_history is 4 2 C 2
quit
