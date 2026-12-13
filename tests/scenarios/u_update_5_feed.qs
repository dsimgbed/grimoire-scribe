# settings: status_mode=1
# settings: updates=preview
# rust-only
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1 GRIMOIRE_SIM_NO_SERVICES=updates GRIMOIRE_SIM_RELEASE_FEED=https://releases.test/newer GRIMOIRE_SIM_RELEASE_PAGES=https://forge.example/example/grimoire/releases/ GRIMOIRE_SIM_OPENS_LINKS=1 PATH=tests/release-curl:/usr/bin:/bin
# Settings > Updates on a platform whose system installs apps itself and names a release feed (rust/src/update.rs,
# the release feed; tests/release-curl/curl stands in for curl, tests/release-curl/newer.json is the answer): the
# page asks the feed as it opens, and the preview branch's newest is a beta newer than this version, with the
# first lines of its notes and Open, which hands the release's page to the system's browser. The stable branch
# is read from the same answer at once, and so is the page opened again within the day; a day later it asks
# again.
clock 1700000000
wait 150
tap library settings
wait 200
tap library settings.cat.0
wait 100
tap library updates
wait 100
expect library.sheet is updates
expect library.update is checking
shot 01-checking
waitfor library.update is newer 9.1.0-beta.1
wait 100
expect library.update.page is https://forge.example/example/grimoire/releases/tag/v9.1.0-beta.1
expect library.update.notes is The Ink pen, a pen that follows your pressure. Every text in Spanish
expect library.update.qr is
shot 02-newer-open
tap library updates.now
wait 100
expect link.opened is https://forge.example/example/grimoire/releases/tag/v9.1.0-beta.1
expect running is 1
expect library.sheet is updates
tap library updates.channel
expect settings.updates is 1
expect library.update is newer 9.0.0
expect library.update.page is https://forge.example/example/grimoire/releases/tag/v9.0.0
wait 100
shot 03-stable
tap library settings.back
wait 100
expect library.sheet is settings
tap library updates
expect library.update is newer 9.0.0
wait 100
clock 1700090000
tap library settings.back
wait 100
tap library updates
expect library.update is checking
waitfor library.update is newer 9.0.0
tap library settings.close
wait 100
expect library.sheet is none
