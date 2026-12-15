# rust-only
# copy: tests/scenarios/ask_book notebooks/spain
# copy: tests/scenarios/coach_fixture send
# env: GRIMOIRE_CHECK_FIT=1
# Coach feedback (fork: Coach, coach_feedback.rs, editor/feedback.rs): a study coach's remarks, fetched while the
# notebook was shut, go into it as it is opened. The fixture queues one file for `spain` with three remarks: two
# on page 2 (one feedback page, badges 1 and 2) and one on page 3 (a second feedback page, badge 3). Each page goes
# right after the page it is about, its badges are squares (Ask's are discs), and a tap on one goes to the page, whose
# top leads back. There is no Ask key here: it all works without Ask.
wait 300
tap library notebook.spain
expect screen is editor
# 4 pages and 2 feedback pages: [1, 2, F1, 3, F2, 4]
expect editor.pages is 6
expect toast is 2 coach feedback pages added
expect editor.page is 1
tap panel next
expect editor.page is 2
shot marked_page
# a tap on badge 1 (square, top right of its box)
tap 1160 935
expect editor.page is 3
shot feedback_page
# the top of the feedback page leads back to page 2
tap 930 200
expect editor.page is 2
tap panel next
tap panel next
expect editor.page is 4
shot marked_page_3
tap 975 700
expect editor.page is 5
shot feedback_page_2
