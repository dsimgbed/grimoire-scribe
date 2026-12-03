# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1
# env: GRIMOIRE_CHECK_FIT=1
# env: GRIMOIRE_LANG=ja
# copy: tests/fixtures/package-store .
# settings: status_mode=1
# z_small_fit_4_store in Japanese (#365): the list's cards leave out the category where their line does not fit
# (ウィジェット · Productivity · 1.0.0 sideways), the package page as in English.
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
