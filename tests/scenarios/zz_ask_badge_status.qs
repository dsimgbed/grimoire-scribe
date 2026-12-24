# settings: status_in_notebooks=1
# rust-only
# copy: tests/scenarios/ask_badge_fixture/nb notebooks/badgenb
# copy: tests/scenarios/ask_badge_fixture/ai ai
# env: GRIMOIRE_AI_CURL=rust/tests/fixtures/ai/fake_curl.py
# Ask's badges and the status bar (fork: Ask, editor/ask.rs badge_screen): a typed prompt asks about the whole page,
# so its badge sits at the page's top right corner, where the status bar is shown over the page in notebooks and
# takes the taps. The badge is drawn just under the bar instead, where a tap on it goes to its answer (page 3).
# It shows as the notebook opens (marks_repaint): the first paint comes before the answers are read.
wait 300
tap library notebook.badgenb
expect screen is editor
expect status.visible is 1
expect status.zone is 0 0 1860 72
expect editor.page is 1
expect editor.ask.badge.1 is 1787 72 73 74
wait 300
expect editor.ask.badge.1.drawn is 1
shot badge_under_bar
# a tap on the badge's middle goes to the answer
tap 1823 109
expect editor.page is 3
