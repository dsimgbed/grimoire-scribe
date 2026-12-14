# settings: status_mode=1
# rust-only
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1 GRIMOIRE_SIM_NO_SERVICES=updates GRIMOIRE_SIM_RELEASE_FEED=https://releases.test/newer GRIMOIRE_SIM_RELEASE_PAGES=https://forge.example/example/grimoire/releases/ GRIMOIRE_SIM_SYSTEM_STATUS=wifi=0 PATH=tests/release-curl:/usr/bin:/bin
# Settings > Updates with a release feed while the system says the Wi-Fi is off (rust/src/update.rs, the release
# feed): nothing is asked, and the check fails at once as one without a network does; Retry finds the same.
wait 150
tap library settings
wait 200
tap library settings.cat.0
wait 100
tap library updates
expect library.update is failed network
wait 100
shot 01-wifi-off
tap library updates.now
expect library.update is failed network
