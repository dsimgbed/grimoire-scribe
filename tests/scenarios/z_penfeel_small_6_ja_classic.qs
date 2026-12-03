# settings: status_mode=1
# settings: theme=classic
# Pen feel on a 1404 x 1872 screen in Japanese and Classic (#362): on every tab, both pages of
# sliders, upright and sideways, nothing cut or overlapping (GRIMOIRE_CHECK_FIT, penset.clash,
# penset.title_cut: Classic's header takes a smaller step for a long title of its own).
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_CHECK_FIT=1
# env: GRIMOIRE_LANG=ja
# rust-only (it opens Pen feel by its Settings row's name)
wait 200
tap library settings
wait 100
tap library settings.cat.3
wait 100
tap library pen-feel
wait 200
expect screen is penset
expect penset.fit is stacked
expect penset.row_h is 90
tap 115 297
wait 100
expect penset.tab is pencil
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.clash is
shot u-pencil-page-2
tap 1029 1782
wait 100
tap 245 297
wait 100
expect penset.tab is mech
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1029 1782
wait 100
tap 375 297
wait 100
expect penset.tab is charcoal
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1029 1782
wait 100
tap 505 297
wait 100
expect penset.tab is ballpoint
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1029 1782
wait 100
tap 635 297
wait 100
expect penset.tab is inkpen
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1029 1782
wait 100
tap 765 297
wait 100
expect penset.tab is marker
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1029 1782
wait 100
tap 895 297
wait 100
expect penset.tab is fountain
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1029 1782
wait 100
tap 1025 297
wait 100
expect penset.tab is calligraphy
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.clash is
shot u-calligraphy-page-2
tap 1029 1782
wait 100
tap 1155 297
wait 100
expect penset.tab is highlighter
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1029 1782
wait 100
tap 1287 297
wait 100
expect penset.tab is eraser
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/1
shot u-eraser
rotate 1
wait 300
expect penset.fit is columns
expect penset.row_h is 116
tap 138 297
wait 100
expect penset.tab is pencil
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.clash is
shot s-pencil-page-2
tap 1497 1314
wait 100
tap 315 297
wait 100
expect penset.tab is mech
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1497 1314
wait 100
tap 492 297
wait 100
expect penset.tab is charcoal
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1497 1314
wait 100
tap 669 297
wait 100
expect penset.tab is ballpoint
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1497 1314
wait 100
tap 846 297
wait 100
expect penset.tab is inkpen
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1497 1314
wait 100
tap 1023 297
wait 100
expect penset.tab is marker
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1497 1314
wait 100
tap 1200 297
wait 100
expect penset.tab is fountain
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1497 1314
wait 100
tap 1377 297
wait 100
expect penset.tab is calligraphy
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.clash is
shot s-calligraphy-page-2
tap 1497 1314
wait 100
tap 1554 297
wait 100
expect penset.tab is highlighter
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/2
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.clash is
tap 1497 1314
wait 100
tap 1732 297
wait 100
expect penset.tab is eraser
expect penset.title_cut is 0
expect penset.clash is
expect penset.page is 1/1
shot s-eraser
rotate 0
wait 300
tap 125 95
wait 200
expect screen is library
quit
