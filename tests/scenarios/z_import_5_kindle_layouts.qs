# settings: status_mode=1
# A Kindle notebook copied into grimoire/import/ (its folder, holding its nbk) becomes a notebook at
# startup with each page on the layout the Scribe wrote it on (issue #480). The notebook is made by
# rust/tests/test_nbk_layouts.rs (scenario_notebook), nothing of a real one: page 1 names no layout and
# is on the notebook's own (ruled lines), page 2 is on the Scribe's none, page 3 on the layout it names
# (a grid). A layout is a template's picture (image paper 0x50...), shown; the Scribe's none is
# Grimoire's blank paper (4); and a page added after page 3 is on page 3's layout, as after any
# template. Pages 1 and 3 hold no ink, so each shows its layout alone: their means differ (ruled
# lines, a grid), and the added page's is page 3's.
# copy: tests/fixtures/scen-kindle import
# rust-only
waitbg
wait 300
shot 01-library-imported
expect screen is library
expect library.items is 1
tap library card.1
wait 600
shot 02-page-1-ruled
expect screen is editor
expect editor.pages is 3
expect editor.page is 1
expect editor.paper_hex has 0x50
expect editor.picture is shown
expect annotate.luma is 251
pentap panel next
wait 400
shot 03-page-2-blank
expect editor.page is 2
expect editor.paper is 4
pentap panel next
wait 400
shot 04-page-3-grid
expect editor.page is 3
expect editor.paper_hex has 0x50
expect editor.picture is shown
expect annotate.luma is 249
pentap panel next
wait 400
shot 05-new-page-grid
expect editor.pages is 4
expect editor.page is 4
expect editor.paper_hex has 0x50
expect editor.picture is shown
expect annotate.luma is 249
pentap panel library
wait 600
expect screen is library
quit
