# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1
# env: GRIMOIRE_CHECK_FIT=1
# copy: tests/fixtures/package-store .
# settings: status_mode=1
# The Package Store's package page on a 1404x1872 screen at 300 dpi (#365), with the fit check on. Sideways, where
# its column is 761 px wide: a description its lines do not hold offers Read more (not only one past 60 words), which
# shows it whole and Show less brings back; the GitHub row leaves out "https://" and GitHub's host where the whole
# address does not fit ("GitHub: grimoire-notes/package-store-contents"; the Repository URL button has the whole
# address). Upright, where it fits, it is as before: no Read more.
wait 300
tap library app.store
wait 500
expect library.store.view is list
waitfor library.store.list.icons is 1
rotate 1
wait 300
rotate 0
wait 300
tap library store.package.com.example.fixture
wait 500
expect library.store.view is detail
expect library.store.desc.more is 0
expect library.ui_has.store.desc.more is 0
rotate 1
wait 300
expect library.store.view is detail
expect library.ui_has.store.desc.more is 1
tap library store.desc.more
wait 300
expect library.store.desc.more is 1
tap library store.desc.more
wait 300
expect library.store.desc.more is 0
expect library.store.view is detail
rotate 0
wait 300
quit
