# rust-only
# copy: tests/scenarios/ask_end_fixture/nb notebooks/endnb
# copy: tests/scenarios/ask_end_fixture/ai ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py
# Ask's answers at the end (fork: Ask, editor/ask.rs ask_next_adds): a notebook of two pages of notes with two
# answer pages after them. On the last page of notes, swiping to the next page (and the panel's arrow, a + there)
# adds a page before the answers and opens it; inside the answers a swipe turns the page as anywhere, and on the
# very last page adds one as it always does.
wait 300
tap library notebook.endnb
expect screen is editor
expect editor.pages is 4
expect editor.page is 1
expect editor.ask.next_adds is 0
tap panel next
expect editor.page is 2
expect editor.pages is 4
expect editor.ask.next_adds is 1
shot plus_on_last_notes
# a one-finger swipe to the next page: a new page before the answers
wait 1100
fpath 1400 1200 500 1220 250
wait 400
expect editor.pages is 5
expect editor.page is 3
expect editor.ask.next_adds is 1
fpath 1400 1200 500 1220 250
wait 400
expect editor.pages is 6
expect editor.page is 4
# the panel's arrow does the same
tap panel next
expect editor.pages is 7
expect editor.page is 5
expect editor.ask.next_adds is 1
shot new_pages
# inside the answers a swipe only turns the page
action last-page
expect editor.page is 7
fpath 500 1200 1400 1180 250
wait 400
expect editor.page is 6
expect editor.ask.next_adds is 0
fpath 1400 1200 500 1220 250
wait 400
expect editor.page is 7
expect editor.pages is 7
# and on the very last page it adds one, as on any last page
fpath 1400 1200 500 1220 250
wait 400
expect editor.pages is 8
expect editor.page is 8
