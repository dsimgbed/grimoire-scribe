# rust-only
# copy: tests/scenarios/ask_end_fixture/nb notebooks/endnb
# copy: tests/scenarios/ask_end_fixture/ai ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py
# settings: gesture_new_page=0
# Ask's answers at the end with "Swiping past the last page adds a page" off (fork: Ask): a swipe on the last page
# of notes goes on into the answers, adding nothing; the panel's arrow still adds a page there, as its + does on
# any last page.
wait 300
tap library notebook.endnb
expect screen is editor
tap panel next
expect editor.page is 2
expect editor.ask.next_adds is 1
wait 1100
fpath 1400 1200 500 1220 250
wait 400
expect editor.page is 3
expect editor.pages is 4
fpath 500 1200 1400 1180 250
wait 400
expect editor.page is 2
tap panel next
expect editor.pages is 5
expect editor.page is 3
