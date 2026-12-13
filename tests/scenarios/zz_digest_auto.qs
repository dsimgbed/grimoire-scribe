# rust-only
# copy: tests/scenarios/digest_book notebooks/spain
# copy: tests/scenarios/digest_auto_fixture ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py FAKE_CURL_REPLY_DIR=tests/scenarios/digest_fixture/replies FAKE_CURL_LOG=build/scen/zz_digest_auto/curl.log GRIMOIRE_CHECK_FIT=1
# The Auto digest row of the Ask sheet's Book section (fork: Digest, ai_sheet.rs): a switch for this PDF's automatic
# digest, saved as `auto = off` in its digest file. The plan file is there from the start (the free background run
# writes it shortly after a book is opened); every chapter is built, so nothing is queued while the sheet is looked at.
# (zz_digest.qs has digest_auto off for every book, where the row reads "Off (all books)" and does nothing.)
wait 300
tap library notebook.spain
expect screen is editor
tap panel ask
expect editor.ask.state is open
expect editor.ask.book is shown
expect editor.ask.book.auto is on
tap panel ask.book.auto
expect editor.ask.state is open
expect editor.ask.book.auto is off
shot sheet_auto_off
# reopened, the switch is still off
tap panel ask.cancel
expect editor.ask.state is closed
tap panel ask
expect editor.ask.book.auto is off
tap panel ask.book.auto
expect editor.ask.book.auto is on
shot sheet_auto_on
