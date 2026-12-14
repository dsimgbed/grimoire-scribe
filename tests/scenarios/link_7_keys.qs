# rust-only
# settings: status_mode=1
# settings: link_on=1
# settings: shortcuts_enabled=1
# env: GRIMOIRE_SIM_ADDRS=en0=192.168.0.20 GRIMOIRE_STATE={state}
# A link sheet takes every key (grimoire-link/2): during the Live question over a notebook page, a page turner's PageDown, a typed
# E (the eraser on a page) and Enter leave the page, the tool and the question as they were, and the link has no
# answer: a key never says yes. Esc answers Don't allow. Then the PDF question: Enter does not import, Back answers
# Decline. With no sheet up, PageDown turns the page again.
wait 200
# a notebook of two pages, open on page 1 (Ctrl+N and Enter in the Library, Ctrl+N a page, PageUp)
key 49 1
wait 100
expect library.sheet is new
key 28 0
wait 300
expect screen is editor
key 49 1
wait 300
expect editor.pages is 2
key 104 0
wait 300
expect editor.page is 1
expect editor.tool not eraser
link peer Lucía’s MacBook
link live
waitfor linkui.sheet is live
wait 1200
key 109 0
wait 300
key 18 0
wait 300
key 28 0
wait 300
expect linkui.sheet is live
expect linkui.ask is Lucía’s MacBook wants to watch this screen
expect editor.page is 1
expect editor.pages is 2
expect editor.tool not eraser
expect linkui.link.answers is
shot 01-keys-swallowed
key 1 0
wait 300
expect linkui.sheet is none
expect linkui.link.answers is live no
# the PDF question: Enter imports nothing, Back is Not now
link pdf 4096 2027 Planner.pdf
waitfor linkui.sheet is pdf
wait 1200
key 28 0
wait 300
expect linkui.sheet is pdf
expect linkui.link.answers is live no
key 158 0
wait 300
expect linkui.sheet is none
expect toast is Not imported.
expect linkui.link.answers is live no|pdf no
# no sheet: the page turner turns the page
key 109 0
wait 300
expect editor.page is 2
quit
