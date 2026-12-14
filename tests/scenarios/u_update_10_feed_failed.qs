# settings: status_mode=1
# rust-only
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1 GRIMOIRE_SIM_NO_SERVICES=updates GRIMOIRE_SIM_RELEASE_FEED=https://releases.test/missing GRIMOIRE_SIM_RELEASE_PAGES=https://forge.example/example/grimoire/releases/ PATH=tests/release-curl:/usr/bin:/bin
# Settings > Updates with a release feed that answers with an error (curl's 22, as a 404 or a refused request
# gives: rust/src/update.rs, the release feed): the check fails, and Retry asks again.
wait 150
tap library settings
wait 200
tap library settings.cat.0
wait 100
tap library updates
waitfor library.update is failed failed
wait 100
shot 01-failed
tap library updates.now
expect library.update is checking
waitfor library.update is failed failed
