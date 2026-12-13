# rust-only
# root: z_nav_3_before
# env: GRIMOIRE_CHECK_FIT=1
# Second half of the restart persistence check: Grimoire starts on the Library
# from z_nav_3_before's data root, loads nav-history.ini intact (4 3 C 1),
# reopening C p1 does not duplicate the current place, and Go back returns to
# B p9 (with the rest of the persisted trail working Back and Forward).
wait 300
expect screen is library
expect editor.nav_history is 4 3 C 1

# Reopen C from the Library: lands on C p1 (same spot as cursor), so history is unchanged
tap library notebook.C
expect editor.notebook_id is C
expect editor.page is 1
expect editor.nav_history is 4 3 C 1

# Go back across the persisted history: C1 -> B9 -> B1, then Forward back to B9 -> C1
action go-back
expect editor.notebook_id is B
expect editor.page is 9
expect editor.nav_history is 4 2 B 9

action go-back
expect editor.notebook_id is B
expect editor.page is 1
expect editor.nav_history is 4 1 B 1

action go-forward
expect editor.notebook_id is B
expect editor.page is 9
expect editor.nav_history is 4 2 B 9

action go-forward
expect editor.notebook_id is C
expect editor.page is 1
expect editor.nav_history is 4 3 C 1
quit
