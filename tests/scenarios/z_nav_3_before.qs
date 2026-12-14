# rust-only
# generate: tests/nav_history_fixture.py
# env: GRIMOIRE_CHECK_FIT=1
# First half of the restart persistence check (z_nav_3_restart starts from this
# root): walk A1 -> B1 -> B9 -> C1 so nav-history.ini is saved at 4 3 C 1, then quit.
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
quit
