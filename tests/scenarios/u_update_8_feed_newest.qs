# settings: status_mode=1
# settings: updates=preview
# rust-only
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1 GRIMOIRE_SIM_NO_SERVICES=updates GRIMOIRE_SIM_RELEASE_FEED=https://releases.test/old GRIMOIRE_SIM_RELEASE_PAGES=https://forge.example/example/grimoire/releases/ GRIMOIRE_SIM_OPENS_LINKS=1 PATH=tests/release-curl:/usr/bin:/bin
# Settings > Updates with a release feed whose newest versions are older than this one on both branches
# (rust/src/update.rs, the release feed). The branch switched while the feed is asked: the answer, which holds
# both, says the newest of the branch the switch is on. Grimoire is up to date; switched back, the other branch's
# newest comes at once from the same answer. Since an answer is taken again for a day, the card keeps Check,
# which asks the feed now.
wait 150
tap library settings
wait 200
tap library settings.cat.0
wait 100
tap library updates
expect library.update is checking
tap library updates.channel
expect settings.updates is 1
expect library.update is checking
waitfor library.update is newest 2.2.0
wait 100
expect library.update.qr is
shot 01-newest
tap library updates.channel
expect settings.updates is 2
expect library.update is newest 2.3.0-beta.2
wait 100
tap library updates.now
expect library.update is checking
waitfor library.update is newest 2.3.0-beta.2
