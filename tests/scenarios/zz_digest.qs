# rust-only
# copy: tests/scenarios/digest_book notebooks/spain
# copy: tests/scenarios/digest_fixture ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py FAKE_CURL_REPLY_DIR=tests/scenarios/digest_fixture/replies FAKE_CURL_LOG=build/scen/zz_digest/curl.log GRIMOIRE_CHECK_FIT=1
# Book digest (fork: Digest, digest_job.rs, ai_sheet.rs Book rows, editor/ask.rs): a notebook with `digest_min_pages`
# document pages (here 6; the fixture has eight, two to a chapter) is a book, and the Ask sheet shows Book rows. Chapter
# outline makes a page at the start of the book that lists the chapters (no Gemini call). Where was I? on a page of the
# last chapter builds the three chapters before it (replies 1 to 3) and then writes the recap (reply 4), which goes in
# on the page before the one asked from. The curl is rust/tests' fake_curl.py, answering call n from replies/<n>.json.
wait 300
tap library notebook.spain
expect screen is editor
expect editor.pages is 8
expect editor.ask.state is closed
expect editor.ask.digest.pages is 0
# The Ask sheet of a book has the Book rows.
tap panel ask
expect editor.ask.state is open
expect editor.ask.book is shown
expect editor.ask.book.proposal is no
shot sheet_book_rows
# digest_auto is off for every book here: the Auto digest row says so, grayed (zz_digest_auto.qs has the switch).
expect editor.ask.book.auto is all-off
# Chapter outline: one page, before the book's first page, named in the Index; it costs no call.
tap panel ask.book.outline
expect editor.ask.state is closed
expect toast is Writing the outline…
waitbg
expect toast is The chapter outline is at the start of the book
expect editor.pages is 9
expect editor.ask.digest.outline is 1
expect editor.ask.digest.pages is 1
# (the open page, the book's first, is the second page now)
expect editor.page is 2
tap panel previous
expect editor.page is 1
expect editor.ask.page.name is Book outline
shot outline_page
# Asking again replaces the outline (it is not inked), it does not add a second one.
tap panel next
tap panel ask
tap panel ask.book.outline
waitbg
expect editor.pages is 9
expect editor.ask.digest.outline is 1
# Where was I? from the last chapter's first page (document page 7, notebook page 8).
tap panel next
tap panel next
tap panel next
tap panel next
tap panel next
tap panel next
expect editor.page is 8
tap panel ask
tap panel ask.book.recap
expect toast is Writing the recap…
waitbg
expect editor.pages is 10
expect editor.ask.digest.recap is 1
expect editor.ask.digest.pages is 2
# (the recap went in before the page it was asked from, which is the page after it now)
expect editor.page is 9
expect toast is Where was I? The recap is on the page before.
tap panel previous
expect editor.page is 8
expect editor.ask.page.name has Where was I?
shot recap_page
