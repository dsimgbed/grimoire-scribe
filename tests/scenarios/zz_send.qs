# rust-only
# generate: tests/map_fixture.py --library 1x2
# copy: tests/scenarios/send_fixture send
# env: GRIMOIRE_SEND_CURL=rust/tests/fixtures/send/fake_curl.py GRIMOIRE_CHECK_FIT=1
# Send to... (fork: Send to GitHub, send_sheet.rs): a notebook's menu offers Send to... when send/destinations.ini
# has a destination for its folder; the sheet picks the destination, Transcribe and the prompt, and Send queues
# the background job: "Sending to ..." at once, then the result's toast. The curl is tests' fake_curl.py
# (relative to the repo, the runner's working directory): test/ok sends, test/denied answers 401.
wait 300
tap library folder.Library
tap library notebook-menu.lib000
expect library.sheet is more
expect library.ui_has.more.send is 1
shot 01-more-menu
tap library more.send
expect library.sheet is send
expect library.send.title is Send “Book 0” (2 pages)
expect library.send.dest is CSS Essay
expect library.send.ocr is on
expect library.send.prompt is strict
shot 02-sheet
tap library send.prompt
expect library.send.prompt is clean
tap library send.ocr
expect library.send.ocr is off
expect library.ui_has.send.prompt is 0
shot 03-sheet-transcribe-off
tap library send.ocr
expect library.send.prompt is clean
tap library send.send
expect library.sheet is none
expect toast is Sending to CSS Essay...
waitbg
expect toast is Sent to CSS Essay
shot 04-sent
# The second destination: its own defaults (no transcription, so no prompt row); GitHub refuses the token.
tap library notebook-menu.lib000
tap library more.send
expect library.send.dest is CSS Essay
tap library send.dest
expect library.send.dest is Denied (test)
expect library.send.ocr is off
expect library.send.prompt is
shot 05-sheet-denied
tap library send.send
waitbg
expect toast is Send failed: GitHub rejected the token (expired?)
shot 06-denied
# Cancel closes the sheet and sends nothing.
tap library notebook-menu.lib000
tap library more.send
tap library send.cancel
expect library.sheet is none
