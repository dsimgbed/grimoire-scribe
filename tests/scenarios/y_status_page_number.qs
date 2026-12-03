# rust-only
# generate: tests/move_pages_fixture.py
# settings: status_size=1
# env: TZ=UTC
# The Zotero bridge's page number in a notebook's status bar (the fork's addition, as the corner showed it before
# 2.3): "p. 1/5" just right of the time and the date, drawn with the bar (status.rs status_page_spot) and turning
# with the page. It is on the panel (dark pixels in its box), and gone where the toolbar stands on it, so it never
# shows through or under the toolbar. The home screen's bar has none: only a notebook shows its page.
# (past the two launch repaints, at 1.2 s and 3.5 s, which refresh the whole screen)
wait 3600
clock 1700000000
expect status.page is
tap library folder.Void
tap library notebook.A
wait 800
expect screen is editor
expect editor.page_ids is 1,2,3,4,5
expect status.page is p. 1/5
waitfor display.stale.0.0.1860.2480 is 0
expect status.page_rect is 258 0 72 78
expect display.dark.258.0.72.78 not 0
# the next page: the number turns
swipe 2 1300 1200 -400 0
wait 600
expect editor.page is 2
expect status.page is p. 2/5
waitfor display.stale.0.0.1860.2480 is 0
expect display.dark.258.0.72.78 not 0
# the toolbar dragged to the top, over its place: the number is left out (the toolbar's own columns stand there)
expect editor.panel_rect is 1704 220 128 1734
drag touch 1737 260 290 0 5
wait 400
waitfor display.stale.0.0.1860.2480 is 0
expect editor.panel_rect is 257 0 128 1734
expect status.page is
quit
