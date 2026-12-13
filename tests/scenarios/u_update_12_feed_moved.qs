# settings: status_mode=1
# settings: updates=stable
# rust-only
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1 GRIMOIRE_SIM_NO_SERVICES=updates GRIMOIRE_SIM_RELEASE_FEED=https://releases.test/moved GRIMOIRE_SIM_RELEASE_PAGES=https://forge.example/example/grimoire/releases/ GRIMOIRE_SIM_OPENS_LINKS=1 PATH=tests/release-curl:/usr/bin:/bin
# Settings > Updates with a release feed whose releases are all under another project's pages (the project moved;
# rust/src/update.rs, the release feed): no page is shown or opened, and the card says the check did not work,
# never "up to date". Nothing is kept for the day: the page opened again asks the feed again.
clock 1700000000
wait 150
tap library settings
wait 200
tap library settings.cat.0
wait 100
tap library updates
expect library.update is checking
waitfor library.update is failed feed
wait 100
expect library.update.page is
shot 01-moved
tap library settings.back
wait 100
tap library updates
expect library.update is checking
waitfor library.update is failed feed
