# rust-only
# settings: shortcuts_enabled=1
# copy: tests/scenarios/anki_decks_fixture/cache anki
# copy: tests/scenarios/anki_decks_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_decks/anki-fake TZ=UTC
# Anki (fork: Anki, anki_decks.rs): the Home row's launcher reads its cache (anki/anki.ini, due=7) and shows
# "Anki · 7"; the helper is the fake (tests/fixtures/anki/fake-anki-sync.sh, scripted by anki-fake/*.json). It is
# not signed in: the sign-in screen takes an e-mail and a masked password on the Library's keyboard (typed by a
# paired keyboard's keys: a 30, b 48, c 46, o 24, p 25, w 17, 1 is 2, 2 is 3 (shift: @), . 52, Enter 28), Sign in
# runs login, the full download (a static line while it lasts) and the deck list. The password is never in a
# probe (anki.password says only how many characters), Sync now with AnkiWeb unreachable says Not synced and keeps
# the decks, and a deck tapped hands off to the editor's Anki review.
wait 300
tap library app.anki
waitfor library.anki.screen is signin
expect library.sheet is anki
expect library.anki.jobs is status
shot signin
# An empty field is told.
tap library anki.signin.go
expect library.anki.note has e-mail and password
expect library.anki.jobs is status
tap library anki.signin.email
wait 100
expect library.sheet is keyboard
key 30 0
key 3 2
key 48 0
key 52 0
key 46 0
key 24 0
expect library.text is a@b.co
key 28 0
wait 300
expect library.sheet is anki
expect library.anki.email is a@b.co
tap library anki.signin.password
wait 100
expect library.sheet is keyboard
key 25 0
key 17 0
key 2 0
expect library.caret is
key 28 0
wait 300
expect library.sheet is anki
expect library.anki.password is 3
shot filled
tap library anki.signin.go
# the field clears at once; the job holds the only copy
expect library.anki.password is 0
waitfor library.anki.screen is downloading
shot downloading
waitfor library.anki.screen is decks
expect library.anki.jobs is status,login,full-download,decks
expect library.anki.decks is 3
expect library.anki.rows is Default|Pashto|Pashto::Words
shot decks
# Sync now with AnkiWeb unreachable (the fake's sync exits 2 with a network error): Not synced, the decks stay.
tap library anki.sync
waitfor library.anki.jobs has sync
waitfor library.anki.status has Not synced
expect library.anki.screen is decks
expect library.anki.decks is 3
expect library.anki.note is Can't reach AnkiWeb. Check the Wi-Fi.
shot offline
# The third deck (Pashto::Words) starts its review.
tap library anki.deck.3
expect editor.mode is anki
expect editor.anki.deck is 1700000000002
expect editor.anki.deck_name is Pashto::Words
quit
