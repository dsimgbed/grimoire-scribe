# rust-only
# copy: tests/scenarios/ask_book notebooks/spain
# copy: tests/scenarios/ask_followup_fixture ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py FAKE_CURL_REPLY_DIR=tests/scenarios/ask_followup_fixture/replies FAKE_CURL_LOG=build/scen/zz_ask_followup/curl.log GRIMOIRE_CHECK_FIT=1
# Ask follow-ups (fork: Ask, ai_answers.rs answer_chain, editor/ask.rs): ink on an answer page is a question about
# that answer. Explain my marks reads it as a new mark (the page is asked about the way a marked page is), and the
# follow-up page goes in right after the answer page it follows (the answers themselves at the end of the book). Its top
# leads back to the answer page, and the answer page's badge to it. Two calls: replies/1.json answers the mark on
# page 2, replies/2.json the question written on its answer.
wait 300
tap library notebook.spain
expect screen is editor
expect editor.pages is 4
# a mark on page 2, asked about: its answer goes after the book, page 5
tap panel next
pen line 700 1000 1100 1040 8 0.6 0.6
wait 400
tap panel ask
expect editor.ask.pages is new-marks
expect editor.ask.rows.pages is Pages: All pages with new marks (1)
tap panel ask.ask
expect toast is Asking Gemini…
waitbg
expect toast is 1 answer page added
expect editor.pages is 5
expect editor.page is 2
# to the answer page, at the end of the book (fork: Ask, answers at the end): nothing new on it yet
action last-page
expect editor.page is 5
tap panel ask
expect editor.ask.ask is disabled
expect editor.ask.line is No new marks to explain
tap panel ask.cancel
shot answer
# a question written on the answer, a circling stroke
pen line 700 1200 1100 1240 8 0.6 0.6
wait 400
pen line 1100 1240 1100 1160 6 0.6 0.6
wait 400
tap panel ask
expect editor.ask.query is explain-marks
expect editor.ask.pages is new-marks
expect editor.ask.rows.pages is Pages: All pages with new marks (1)
expect editor.ask.ask is enabled
shot sheet
tap panel ask.ask
expect toast is Asking Gemini…
waitbg
expect toast is 1 answer page added
# the follow-up sits right after the answer page it follows
expect editor.pages is 6
expect editor.page is 5
tap panel next
expect editor.page is 6
shot followup
tap panel previous
expect editor.page is 5
# the follow-up's top leads back to the answer page, the answer page's badge to the follow-up
tap panel next
expect editor.page is 6
tap 930 200
expect editor.page is 5
shot badges
tap 1177 1122
expect editor.page is 6
