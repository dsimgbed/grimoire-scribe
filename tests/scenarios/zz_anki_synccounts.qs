# rust-only
# copy: tests/scenarios/anki_synccounts_fixture/cache anki
# copy: tests/scenarios/anki_synccounts_fixture/fake anki-fake
# env: GRIMOIRE_ANKI_BIN=tests/fixtures/anki/fake-anki-sync.sh FAKE_ANKI_DIR=build/scen/zz_anki_synccounts/anki-fake TZ=UTC
# Anki's deck list says what the last sync moved (fork: Anki, anki_decks.rs). Signed in, last synced long ago, so
# opening the list syncs; the fake's sync.json carries the helper's counts (5 changes sent, 3 received, 2 media
# files down). The line under "Last sync" counts changes, never cards. It is hidden while a sync runs and there
# again after the next one (the fake's Status always says "long ago", so every visit syncs).
wait 300
tap library app.anki
waitfor library.anki.jobs has sync
waitfor library.anki.screen is decks
waitfor library.anki.summary has sent
expect library.anki.summary is 5 changes sent · 3 changes received · 2 media files
expect library.anki.status has Last sync
shot counts
tap library anki.close
wait 200
tap library app.anki
waitfor library.anki.jobs has sync
waitfor library.anki.summary has sent
expect library.anki.summary is 5 changes sent · 3 changes received · 2 media files
shot reopened
quit
