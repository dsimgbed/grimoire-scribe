# rust-only
# settings: status_mode=1
# settings: mirror_pdf=0
# env: GRIMOIRE_TEST_SESSION_AUDIO=rust/tests/fixtures/audio/speech60.m4a GRIMOIRE_AUDIO_SINK=tests/fixtures/audio/fake-sink.sh GRIMOIRE_AUDIO_OUT=build/scen/zz_session_1/sink.out GRIMOIRE_AUDIO_HEADPHONES=1 GRIMOIRE_CHECK_FIT=1
# Ink + audio sessions (fork: Sessions): start a session, draw 3 strokes on page 1, erase the
# middle stroke, turn to page 2 and draw 1 stroke, stop the session (auto-attaching the fixture
# audio via GRIMOIRE_TEST_SESSION_AUDIO at offset 0), tap the speaker badge to open the player bar,
# tap Replay ink, verify pen input during replay is ignored and live strokes never change, and
# close the bar to restore the live page.
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap library paper.1
wait 100
tap library create
wait 400
expect screen is editor
action tool:ballpoint
# Start ink session
action session
wait 200
expect editor.session.active is 1
shot 01-recording
# Page 1: 3 strokes spaced in time, then stroke-erase the middle one
pen line 350 700 1200 720 30 0.6 0.6
pen leave
wait 350
pen line 350 950 1200 970 30 0.6 0.6
pen leave
wait 350
pen line 350 1200 1200 1220 30 0.6 0.6
pen leave
wait 350
expect editor.strokes is 3
eraser line 750 900 750 1020 15
pen leave
wait 350
expect editor.strokes is 2
# Turn to page 2 and write 1 stroke
tap panel next
wait 300
expect editor.page is 2
pen line 450 850 1300 900 30 0.6 0.6
pen leave
wait 300
expect editor.strokes is 1
# Stop session (first tap asks, second stops) -> headless hook attaches speech60.m4a with offset 0
action session
expect editor.session.active is 1
action session
wait 200
expect editor.session.active is 0
expect editor.session.badge is 1
# Return to page 1 (2 live strokes)
action previous-page
wait 200
expect editor.page is 1
expect editor.strokes is 2
expect editor.session.badge is 1
# Open player bar via speaker badge
tap panel session.badge
wait 200
expect editor.session.bar is 1
expect editor.session.replay is 0
shot bar
# Enter Replay ink mode
tap panel session.replay
wait 200
expect editor.session.replay is 1
# Attempt pen ink during replay -> ignored, live stroke count stays 2
pen line 400 1500 1100 1550 20 0.6 0.6
pen leave
wait 100
expect editor.strokes is 2
# Wait for audio stream warm-up to begin reporting positions, then let replay advance 1500 ms
waitfor editor.session.pos_ms not 0
wait 1500
shot replay
expect editor.strokes is 2
# Close bar -> restores live page cleanly
tap panel session.close
wait 200
expect editor.session.replay is 0
expect editor.session.bar is 0
expect editor.strokes is 2
shot restored
quit
