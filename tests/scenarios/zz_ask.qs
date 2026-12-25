# rust-only
# copy: tests/scenarios/ask_book notebooks/spain
# copy: tests/scenarios/ask_fixture ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py FAKE_CURL_REPLY_DIR=tests/scenarios/ask_fixture/replies GRIMOIRE_CHECK_FIT=1
# Ask (fork: Ask, ai_sheet.rs, editor/ask.rs): with ai/gemini_key and a curl, the editor's panel has a ? button that
# opens the Ask sheet. Its rows cycle (Explain my marks reads the pages with new marks), Ask queues the background
# job (the notebook's fixture is "Spain 1492", four pages), and the answer pages come in after the pages they answer,
# with numbered badges on the marks. The curl is rust/tests' fake_curl.py (relative to the repo, the runner's
# working directory), which answers every call from replies/1.json.
wait 300
tap library notebook.spain
expect screen is editor
expect editor.pages is 4
expect editor.ask.state is closed
# a mark on page 2 and one on page 3
tap panel next
pen line 700 1000 1100 1040 8 0.6 0.6
wait 400
tap panel next
pen line 700 1300 1100 1340 8 0.6 0.6
wait 400
# The sheet: Explain my marks, the pages with new marks, nearby pages, the web on.
tap panel ask
expect editor.ask.state is open
expect editor.ask.query is explain-marks
expect editor.ask.pages is new-marks
expect editor.ask.context is nearby
expect editor.ask.web is on
expect editor.ask.ask is enabled
expect editor.ask.rows.pages is Pages: All pages with new marks (2)
shot sheet
# Context cycles Nearby, Section, and (no PDF to find here) back to Nearby.
tap panel ask.context
expect editor.ask.context is section
expect editor.ask.rows.context is Context: This section (pp. 1-3)
tap panel ask.context
expect editor.ask.context is nearby
tap panel ask.context
expect editor.ask.context is section
# Another query resets the other rows to its own: one page, no web, nearby pages.
tap panel ask.query
tap panel ask.queries.1
expect editor.ask.query is check-notes
expect editor.ask.pages is this-page
expect editor.ask.context is nearby
expect editor.ask.web is off
tap panel ask.web
expect editor.ask.web is on
shot sheet-check-notes
# The query row opens the list of queries; a tap on one of them chooses it (check-notes, background-brief, quiz-me, pashto, handwritten, explain-marks).
tap panel ask.query
tap panel ask.queries.2
expect editor.ask.query is background-brief
tap panel ask.query
tap panel ask.queries.3
expect editor.ask.query is quiz-me
tap panel ask.query
tap panel ask.queries.4
expect editor.ask.query is pashto
expect editor.ask.pages is new-marks
expect editor.ask.web is off
tap panel ask.query
tap panel ask.queries.5
expect editor.ask.query is handwritten
expect editor.ask.pages is this-page
expect editor.ask.web is on
tap panel ask.query
tap panel ask.queries.0
expect editor.ask.query is explain-marks
expect editor.ask.pages is new-marks
expect editor.ask.web is on
# Cancel sends nothing.
tap panel ask.cancel
expect editor.ask.state is closed
# Ask: the static notice, then the answers come in at the end of the notebook, in order (fork: Ask, answers at the end).
tap panel ask
tap panel ask.ask
expect editor.ask.state is closed
expect toast is Asking Gemini…
waitbg
expect toast is 2 answer pages added
expect editor.pages is 6
# (the open page, 3, stays page 3: the answers went in after page 4)
expect editor.page is 3
shot after-ask
action last-page
tap panel previous
expect editor.page is 5
shot answer
# The answer's heading links back to its mark, and the mark's badge to its answer.
tap 930 200
expect editor.page is 2
shot badges
tap 603 451
expect editor.page is 5
# Nothing new to ask about now: Explain my marks is off.
tap panel ask
expect editor.ask.state is open
expect editor.ask.pages is new-marks
expect editor.ask.ask is disabled
expect editor.ask.line is No new marks to explain
shot sheet-nothing-new
tap panel ask.cancel
# A new mark on page 2 makes it ask again, about that page alone (the answer's heading leads back to it).
tap 930 200
expect editor.page is 2
pen line 700 1500 1100 1540 8 0.6 0.6
wait 400
tap panel ask
expect editor.ask.pages is new-marks
expect editor.ask.ask is enabled
expect editor.ask.rows.pages is Pages: All pages with new marks (1)
shot sheet-one-new
tap panel ask.cancel
# An answer that lands while the Pages view is up goes in only once it is closed: what the view ticked is kept by
# page index, and an insert before it would move the ticks onto other pages.
tap panel ask
expect editor.ask.pages is new-marks
tap panel ask.ask
expect toast is Asking Gemini…
pentap panel pages
wait 400
expect editor.modal is pages
tap panel pages.multi
tap panel pages.page.5
expect editor.ticked is 1
waitbg
expect toast is Gemini's answers are ready
expect editor.pages is 6
expect editor.ticked is 1
tap 125 95
wait 600
expect editor.modal is none
expect editor.pages is 7
expect toast is 1 answer page added
# Nor mid stroke: a Check my notes answer waits for the pen to lift.
tap panel ask
tap panel ask.query
tap panel ask.queries.1
expect editor.ask.query is check-notes
tap panel ask.ask
expect toast is Asking Gemini…
pen down 700 1700 0.6
pen move 800 1720 0.6
expect editor.owner is draw pen
waitbg
expect editor.pages is 7
pen move 900 1700 0.6
pen up 1000 1720
wait 600
expect editor.pages is 8
