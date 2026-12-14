# settings: status_mode=1
# settings: updates=stable
# (The stable branch pinned: on Automatic the branch would follow VERSION, a beta now and then.)
# rust-only
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1 GRIMOIRE_LANG=es GRIMOIRE_CHECK_FIT=1 GRIMOIRE_SIM_NO_SERVICES=updates GRIMOIRE_SIM_RELEASE_FEED=https://releases.test/newer GRIMOIRE_SIM_RELEASE_PAGES=https://forge.example/example/grimoire/releases/ PATH=tests/release-curl:/usr/bin:/bin
# Settings > Updates on a platform with a release feed whose system opens no links (rust/src/update.rs, the
# release feed), in Spanish, upright and sideways, every text checked for fit: on the stable branch the newest
# is 9.0.0. The card shows the release's notes, its page's address and the
# page's QR code for a phone, and no Open.
wait 150
tap library settings
wait 200
tap library settings.cat.0
wait 100
tap library updates
wait 100
expect library.update is checking
waitfor library.update is newer 9.0.0
wait 100
expect settings.updates is 1
expect library.update.page is https://forge.example/example/grimoire/releases/tag/v9.0.0
expect library.update.qr is 1
shot 01-newer-qr
rotate 1
wait 300
expect library.update.qr is 1
shot 02-newer-qr-sideways
rotate 0
wait 300
expect library.update.qr is 1
