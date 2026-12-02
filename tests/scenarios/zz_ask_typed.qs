# rust-only
# copy: tests/scenarios/ask_book notebooks/spain
# copy: tests/scenarios/ask_typed_fixture ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py FAKE_CURL_REPLY_DIR=tests/scenarios/ask_typed_fixture/replies GRIMOIRE_CHECK_FIT=1
# Ask typed prompts (fork: Ask, ai_sheet.rs): the sheet's sixth row, Type a prompt, opens a card with the keyboard docked
# under it (and the Also save as a preset toggle); Done asks Gemini about this page with the words typed.
wait 300
tap library notebook.spain
expect screen is editor
expect editor.pages is 4
tap panel ask
expect editor.ask.view is main
shot sheet
tap panel ask.type
expect editor.ask.view is type
expect editor.ask.type.save is off
expect editor.ask.kb.title is Your prompt
shot type
# Done with nothing typed is refused; the keyboard stays.
tap panel ask.kb.done
expect toast is Type a prompt first
expect editor.ask.view is type
tap panel ask.kb.t
tap panel ask.kb.l
tap panel ask.kb.d
tap panel ask.kb.r
expect editor.ask.kb.text is tldr
tap panel ask.kb.done
expect toast is Asking Gemini…
expect editor.ask.state is closed
waitbg
expect toast is 1 answer page added
expect editor.pages is 5
expect editor.page is 1
shot answered
