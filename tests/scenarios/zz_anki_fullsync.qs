# rust-only
# copy: tests/scenarios/anki_fullsync_fixture/cache anki
# copy: tests/scenarios/anki_fullsync_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_fullsync/anki-fake TZ=UTC
# Anki's full-sync choice (fork: Anki, anki_decks.rs). Signed in, last synced long ago, so opening the list syncs, and
# AnkiWeb asks for a full sync (the fake's sync.json: full_required, 2 reviews not on AnkiWeb, upload allowed).
# Nothing is acted on: the screen offers Download from AnkiWeb (with the 2 reviews it would lose) and Upload from
# Kindle, which asks once more. Cancel there goes back to the decks with no upload started; Download then
# replaces this Kindle's cards and shows the decks.
wait 300
tap library app.anki
waitfor library.anki.screen is fullsync
expect library.anki.unsynced is 2
expect library.anki.upload is yes
expect library.anki.jobs is status,decks,sync
shot fullsync
tap library anki.full.upload
expect library.anki.screen is confirm
shot confirm
tap library anki.full.cancel
expect library.anki.screen is decks
expect library.anki.decks is 3
expect library.anki.status has Not synced
expect library.anki.jobs not has full-upload
shot cancelled
# Sync again: still a full sync. This time Download.
tap library anki.sync
waitfor library.anki.screen is fullsync
tap library anki.full.download
waitfor library.anki.screen is decks
expect library.anki.jobs has full-download
expect library.anki.jobs not has full-upload
expect library.anki.status has Last sync
shot downloaded
quit
