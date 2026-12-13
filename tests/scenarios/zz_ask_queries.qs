# rust-only
# copy: tests/scenarios/ask_book notebooks/spain
# copy: tests/scenarios/ask_fixture ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py FAKE_CURL_REPLY_DIR=tests/scenarios/ask_fixture/replies GRIMOIRE_CHECK_FIT=1
# Ask query list (fork: Ask): a tap on the Query row opens a card listing the queries; a row picks one.
wait 300
tap library notebook.spain
expect screen is editor
tap panel ask
expect editor.ask.state is open
expect editor.ask.query is explain-marks
tap panel ask.query
expect editor.ask.view is queries
shot list
tap panel ask.queries.4
expect editor.ask.query is pashto
expect editor.ask.view is main
shot chosen
