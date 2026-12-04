# rust-only
# copy: tests/scenarios/ask_book notebooks/spain
# copy: tests/scenarios/ask_prompt_fixture ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py FAKE_CURL_REPLY_DIR=tests/scenarios/ask_prompt_fixture/replies GRIMOIRE_CHECK_FIT=1
# Ask prompt boxes (fork: Ask, editor/ask.rs, ai_prompts.rs): the sheet's Draw a prompt box row closes it and starts
# box mode; the pen's drag is the box's two corners (a drag under 5 mm a side makes none); the box is painted
# over the page, dashed, with a "?" tag; the handwritten words in it are asked with the Handwritten query, the
# box then painted lighter with the answer's badge at its corner; a finger's tap on the box's tag opens its menu
# (a tap inside it, away from the tag and the border, leaves what is under it alone),
# where the words Gemini read can be saved as a preset of the reader's own, which the Query row then cycles to.
wait 300
tap library notebook.spain
expect screen is editor
expect editor.pages is 4
expect editor.ask.boxes is 0
expect editor.ask.box_mode is off
# Draw a prompt box: the sheet closes, box mode is on.
tap panel ask
expect editor.ask.state is open
tap panel ask.box
expect editor.ask.state is closed
expect editor.ask.box_mode is on
expect toast is Drag a box with the pen
# A pen tap makes no box, and ends box mode.
pentap 700 700
pen leave
expect editor.ask.boxes is 0
expect editor.ask.box_mode is off
expect toast is No prompt box drawn
# Again: a 600 x 300 px drag.
tap panel ask
tap panel ask.box
expect editor.ask.box_mode is on
pen down 400 800 0.6
pen move 700 950 0.6
pen move 1000 1100 0.6
pen up 1000 1100
wait 300
expect editor.ask.boxes is 1
expect editor.ask.box_mode is off
shot box
# The reader's words in the box, as ink.
pen line 480 900 900 960 8 0.6 0.6
wait 400
# The sheet: Handwritten is chosen, with the one box waiting.
tap panel ask
expect editor.ask.query is handwritten
expect editor.ask.line has 1 handwritten prompt
expect editor.ask.ask is enabled
shot sheet
tap panel ask.ask
expect toast is Asking Gemini…
waitbg
expect toast is 1 answer page added
expect editor.pages is 5
# (the answer page went in after page 1, which stays open: the box is painted lighter, the badge at its corner)
expect editor.page is 1
expect editor.ask.boxes is 1
shot asked
# A finger's tap inside the box, away from its tag and border, opens nothing; one on its tag opens its menu:
# asked, and Gemini read the words, so they can be saved.
tap 700 1000
expect editor.ask.state is closed
tap 420 820
expect editor.ask.state is open
expect editor.ask.view is box-menu
expect editor.ask.menu.ask is Ask again
expect editor.ask.menu.save is enabled
shot menu
tap panel ask.menu.save
expect editor.ask.view is save
expect editor.ask.line has Who were the Catholic Monarchs?
shot save
# The name is typed on the keyboard under the card: its text is Gemini's words, cut short; clear it, type "Kings".
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
tap panel ask.kb.del
expect editor.ask.kb.text is
tap panel ask.kb.k
tap panel ask.kb.i
tap panel ask.kb.n
tap panel ask.kb.g
tap panel ask.kb.s
expect editor.ask.kb.text is kings
tap panel ask.kb.done
expect editor.ask.state is closed
expect toast is Saved preset “kings”
# The Query row cycles to it (after the five and Handwritten), with a Delete button at the row's end.
tap panel ask
expect editor.ask.query is explain-marks
tap panel ask.query
tap panel ask.query
tap panel ask.query
tap panel ask.query
tap panel ask.query
expect editor.ask.query is handwritten
tap panel ask.query
expect editor.ask.query.label is kings
shot own-preset
tap panel ask.cancel
expect editor.ask.state is closed
