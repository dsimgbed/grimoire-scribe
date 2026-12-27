# rust-only
# generate: tests/map_fixture.py --library 1x2
# copy: tests/scenarios/drivesync_deferred_fixture sync
# env: GRIMOIRE_CHECK_FIT=1
# The Sync sheet after a run that held files back: no "Up to date", a line saying they wait for
# "Sync now", and a root file's timeout named as one (not as "No network").
wait 300
tap library add
tap library add.drive-sync
expect library.sheet is drive-sync
expect library.sync.counts is
expect library.sync.deferred is 2 files wait for Sync now
expect library.sync.error has Drive was too slow
shot 01-sheet-deferred
tap library sync.close
expect library.sheet is none
