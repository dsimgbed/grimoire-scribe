# settings: status_mode=1
# settings: gestures=0
# settings: shortcuts_enabled=1
# rust-only
# env: GRIMOIRE_PACKAGE_STORE_OFFLINE=1
# copy: tests/fixtures/apppkg .
# copy: tests/fixtures/package-store .
# The All apps page's tiles come back to it (2.4, the owner on 2.4.0-beta.1: "yes apps tiles should return to
# apps"; library.sheet 301 is the page). Opened from the page: Files' Back at its root, Share's Esc, the Package
# Store's Back and Esc, and an installed app's Back (Esc) return to it; Share's and the Store's X still close them to
# the Library. The Store's list has no Back arrow (its X alone, as Share's), so Esc is its Back there; a package's
# Back arrow is still its list. Opened from the home row, Files' Back and the Store's Esc go to the Library as before.
wait 300
expect library.apps is com.example.fixture
# Files from the page: its Back at the root is the page
tap library apps
wait 200
expect library.sheet is 301
tap library app.files
wait 400
expect files.open is 1
expect files.place is root
shot 01-files-from-apps
tap library files.back
wait 300
expect files.open is 0
expect library.sheet is 301
shot 02-files-back-apps
# Share from the page: Esc is the page; its X closes it to the Library
tap library app.share
wait 400
expect screen is share
key 1 0
wait 300
expect screen is library
expect library.sheet is 301
tap library app.share
wait 400
expect screen is share
tap share done
wait 300
expect screen is library
expect library.sheet is none
# the Package Store from the page: Esc is the page, after a package's Back arrow too; its X is the Library
tap library apps
wait 200
tap library app.store
wait 400
expect library.sheet is store
expect library.store.view is list
key 1 0
wait 300
expect library.sheet is 301
tap library app.store
wait 400
expect library.sheet is store
tap library store.package.com.example.fixture
wait 500
expect library.store.view is detail
tap library store.back
wait 300
expect library.sheet is store
expect library.store.view is list
key 1 0
wait 300
expect library.sheet is 301
tap library app.store
wait 400
expect library.sheet is store
tap library store.close
wait 300
expect library.sheet is none
# an installed app from the page: Back (Esc) is the page
tap library apps
wait 200
tap library app.com.example.fixture
wait 400
expect library.app.open is 1
key 1 0
wait 300
expect library.app.open is 0
expect library.sheet is 301
shot 03-app-back-apps
tap library apps.close
wait 300
expect library.sheet is none
# from the home row: Files' Back and the Store's Esc are the Library
tap library app.files
wait 400
expect files.open is 1
tap library files.back
wait 300
expect files.open is 0
expect library.sheet is none
tap library app.store
wait 400
expect library.sheet is store
key 1 0
wait 300
expect library.sheet is none
quit
