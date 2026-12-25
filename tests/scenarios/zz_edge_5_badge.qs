# Corner and edge gestures (fork: Edge gestures): a corner's tap on a badge opens what the badge numbers, as
# the page's own tap would, and the corner's action does not run; elsewhere in the corner, and on the unmarked
# top of an answer page (whose tap otherwise goes back), the corner's tap is still the corner's. The reply in
# edge_badge_fixture puts page 1's answer badge in the bottom-right corner (the top-right one is the Zotero bar's
# here: the fixture is a Zotero document); the map binds tap-bottom-right to first-page and tap-top-left to
# previous-page, so neither lands where the badge or the answer page's go-back would. With answers at the end
# (fork: Ask), page 1's answer is the notebook's last page, 5.
# rust-only
# copy: tests/scenarios/ask_book notebooks/spain
# copy: tests/scenarios/edge_badge_fixture ai
# copy: tests/fixtures/edge-gestures-badge .
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py FAKE_CURL_REPLY_DIR=tests/scenarios/edge_badge_fixture/replies
# settings: status_mode=1
wait 300
tap library notebook.spain
expect screen is editor
expect editor.pages is 4
pen line 700 1000 1100 1040 8 0.6 0.6
wait 400
tap panel ask
tap panel ask.ask
waitbg
expect toast is 1 answer page added
expect editor.pages is 5
expect editor.page is 1
pen leave
# the pen window: contact-level touch after the pen waits it out (and the toast over the bottom goes)
wait 3000
shot badge
# the badge, inside the bottom-right corner: its answer (page 5) opens; the corner's first-page does not run
touch down 1792 2398
wait 60
touch up 1792 2398
wait 200
expect editor.page is 5
expect edge.fired is 0
# on the answer page the top's tap would go back to page 1; in the corner it is the corner's: the page before
touch down 40 130
wait 60
touch up 40 130
wait 200
expect editor.page is 4
expect edge.last is tap-top-left
expect edge.fired is 1
