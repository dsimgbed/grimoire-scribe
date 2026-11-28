# rust-only
# root: y_status_restart_1_upgrade_off
# env: TZ=UTC
# A restart after y_status_restart_1_upgrade_off hid the notebook's bar (#337): no What's new again, and the bar
# still hidden in the notebook (the upgrade runs once, so status_on 0 is kept); a tap on its top strip brings it back
# and saves that, and the top strip of Settings over the notebook, its Status bar page, the Pages view, the Library
# and an app leaves it as it is.
clock 1795772460
wait 3600
expect library.sheet is none
expect settings.status_on is 0
expect status.visible is 1
tap library notebook.ideas
wait 800
expect screen is editor
expect status.visible is 0
expect status.zone is 0 0 0 0
tap 600 36
wait 400
expect status.visible is 1
expect settings.status_on is 1
touch down 930 40
touch move 930 140
wait 150
expect quick is 1
touch up 930 140
wait 100
tap panel quick.settings
wait 300
expect editor.modal is settings
tap 600 36
wait 300
expect settings.status_on is 1
tap 930 20
wait 300
expect settings.status_on is 1
tap library settings.cat.2
wait 100
tap library status-bar
wait 200
tap 600 36
wait 300
expect settings.status_on is 1
tap library display.done
wait 300
expect editor.modal is none
expect status.visible is 1
tap panel pages
wait 600
expect editor.modal is pages
tap 600 36
wait 300
expect settings.status_on is 1
tap 930 20
wait 300
expect settings.status_on is 1
tap panel pages.back
wait 600
expect editor.modal is none
expect status.visible is 1
expect settings.status_on is 1
tap panel library
wait 600
expect screen is library
tap 930 40
wait 300
expect settings.status_on is 1
tap library settings
wait 300
tap 600 36
wait 300
expect settings.status_on is 1
tap library settings.cat.2
wait 100
tap library status-bar
wait 300
tap 600 36
wait 300
expect settings.status_on is 1
tap library display.done
wait 300
tap library app.com.example.calculator
wait 600
expect library.app.open is 1
tap 930 40
wait 300
tap 600 20
wait 300
expect settings.status_on is 1
swipe 2 930 2200 0 -1000
wait 400
expect library.app.open is 0
expect settings.status_on is 1
quit
