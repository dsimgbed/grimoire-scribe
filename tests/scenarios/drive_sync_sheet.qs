# rust-only
# generate: tests/map_fixture.py --library 1x2
# copy: tests/scenarios/drivesync_fixture sync
# env: GRIMOIRE_SYNC_CURL=rust/tests/fixtures/drivesync/fake_curl.py GRIMOIRE_CHECK_FIT=1
# Sync with Drive (fork: Drive sync, drivesync_job.rs + drivesync_sheet.rs):
# - Library + menu offers "Sync with Drive" when sync/google.ini exists.
# - Tapping it opens the Sync sheet showing the fixture last.ini (ok variant: relative time + counts).
# - "Phone sign-in" opens the full-width QR code (upright and sideways) and hides it on Back.
# - "Sync now" runs the background job against fake_curl.py (401 invalid_grant -> NeedsSignIn),
#   re-writes last.ini with the error variant, refreshes the sheet, and toasts "Sync needs sign-in".
wait 300
tap library add
expect library.sheet is 302
expect library.ui_has.add.drive-sync is 1
shot 01-add-menu
tap library add.drive-sync
expect library.sheet is drive-sync
expect library.sync.mode is status
expect library.sync.time has Last sync:
expect library.sync.counts has Uploaded 2
expect library.sync.counts has Downloaded 1
expect library.sync.error is
shot 02-sheet-ok
tap library sync.phone
expect library.sync.mode is qr
expect library.sync.qr is 1
expect library.sync.qr_matches is 1
shot 03-phone-qr
rotate 1
wait 300
expect library.sync.qr is 1
expect library.sync.qr_matches is 1
shot 04-phone-qr-sideways
rotate 0
wait 300
tap library sync.qr_back
expect library.sync.mode is status
expect library.sync.qr is 0
tap library sync.now
expect toast is Syncing with Drive...
waitbg
expect toast is Sync needs sign-in
expect library.sync.error is Sync needs sign-in
# A run that failed never reads "Up to date".
expect library.sync.counts is
shot 05-sheet-error
tap library sync.close
expect library.sheet is none
