# settings: status_mode=1
# settings: updates=stable
# rust-only
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1 GRIMOIRE_SIM_NO_SERVICES=updates GRIMOIRE_SIM_RELEASE_FEED=https://releases.test/newer GRIMOIRE_SIM_RELEASE_PAGES=https://forge.example/example/grimoire/releases/ GRIMOIRE_SIM_OPENS_LINKS=fail GRIMOIRE_SIM_SIZE=1404x1872 PATH=tests/release-curl:/usr/bin:/bin
# Settings > Updates with a release feed, on a system that says it opens links and then does not open the
# release's page (rust/src/update.rs, the release feed): the card shows Open first; once the system refuses, it
# shows the page's address and its QR code in its place. At 1404x1872, the smallest screen.
wait 150
tap library settings
wait 200
tap library settings.cat.0
wait 100
tap library updates
waitfor library.update is newer 9.0.0
wait 100
expect library.update.qr is
tap library updates.now
wait 100
expect link.opened is
expect library.update.qr is 1
shot 01-refused-qr
