# settings: status_mode=1
# settings: updates=stable
# rust-only
# copy: tests/fixtures/release-feed-planted .cache
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1 GRIMOIRE_SIM_NO_SERVICES=updates GRIMOIRE_SIM_RELEASE_FEED=https://releases.test/newer GRIMOIRE_SIM_RELEASE_PAGES=https://forge.example/example/grimoire/releases/ GRIMOIRE_SIM_OPENS_LINKS=1 PATH=tests/release-curl:/usr/bin:/bin
# Settings > Updates with a release feed, and a cached answer someone else wrote into the data folder
# (.cache/release-feed, which USB or another app can write: rust/src/update.rs, the release feed). It is for this
# feed and from a minute before, but its releases' page is not one of the feed's: the cache is no answer, the page
# asks the feed, and the card offers the feed's own release, never the planted 99.0.0.
clock 1700000060
wait 150
tap library settings
wait 200
tap library settings.cat.0
wait 100
tap library updates
expect library.update is checking
waitfor library.update is newer 9.0.0
wait 100
expect library.update.page is https://forge.example/example/grimoire/releases/tag/v9.0.0
tap library updates.now
wait 100
expect link.opened is https://forge.example/example/grimoire/releases/tag/v9.0.0
