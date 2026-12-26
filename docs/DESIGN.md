# Grimoire: a homebrew notebook for the Kindle Scribe 2

Grimoire is a standalone notebook app for a jailbroken Kindle Scribe 2 (2024, "Pisco",
MTK Bellatrix3, 1860x2480 @ 300 ppi, firmware 5.19 and 5.20, hard-float userland). The 2022
Scribe has the same panel; the Scribe 3 and the Scribe Colorsoft have a 1986x2648 one, also at 300 ppi, and
notebooks keep their page size between the two.
Launched from a Library scriptlet (documents/Grimoire.sh), or from KOReader through its Grimoire
plugin. One static binary (musl, armhf), no runtime dependencies.
A desktop simulator (SDL3) and an SDL-free headless script runner exist for development.

## Requirements (from the owner)

1. Paper: narrow rule, medium (college) rule, wide rule, sheet music. (Blank is a bonus 5th.)
2. Library: see notebooks, create notebooks, come back to them later (reopens at the last page).
3. Native pen: Scribe pen over the Wacom EMR digitizer (evdev), pressure + tilt, eraser end.
4. Drawing tools (three at first, nine now: pencil, mechanical pencil, charcoal, ballpoint,
   Ink pen, marker, Spray, calligraphy pen, highlighter; the Ink pen took the fineliner's
   place in 2.3.0-beta.2, and is the default tool, and the Spray the fountain pen's in 2.4; the
   highlighter has a second tip since 2.4, the Shader, #400, a tool of its own in memory). Each tool has its OWN
   tweakable pressure and tilt sensitivity (plus width/darkness ranges).
5. A floating side panel: draggable, collapses into a small box on a click, expands on a
   click. Holds tools, undo/redo, pages, paper, pen settings, back to library.

## Units and coordinates

- Screen: portrait, origin top-left, pixels. `App.w x App.h` (1860x2480 on the Scribe 2).
- Page: pixels at the notebook's page size, `page_w x page_h` in notebook.ini, which is the screen
  it was made on and stays so wherever it is opened (docs/FORMAT.md, Page size). On a screen of
  that size, upright, page = screen; on the other Scribe size the editor fits the page to the
  screen (below). Every page file also stores the size it was written at; one of another size
  than its notebook's (an older version scaled it to its screen) has its points scaled back when
  it is read (`scale_page` in store.c).
- `dpi` is passed everywhere sizes are physical (`mm_to_px(mm, dpi)`), 300 on every Scribe.
- Gray: 8-bit, 0 = black, 255 = white. Everything renders into `Canvas` (8-bit gray).

## Layers / modules (src/)

| file | owns | depends on |
|---|---|---|
| common.h / util.c | Rect math, mm_to_px, clampf, time, logging, string helpers, dates (in the language in use) | - |
| i18n.h/.c | the language in use, lookups in the embedded catalogs (po/*.mo) with English fallback, plural rules, the language list (see Languages) | common |
| canvas.h/.c | 8-bit gray canvas, clip, fill, AA lines/discs, ink deposit, blit, downsample | common |
| font.h/.c | stb_truetype text from embedded fonts; faces by role (regular, bold, title, caps, fixed) mapped per theme: Classic = its font (`FONT_FAMILIES`, Rust only, 2.1: Terminess Nerd Font Mono by default, cut down to Terminus's text and the Material Design icons the app draws, `assets/terminess-keep.txt`; or Atkinson Hyperlegible Next, Noto Sans or Literata, settings.ini `font=`: the family's Regular for text, its Bold for bold, titles and caps, each drawn at its own scale), Gothic = pixel faces Jersey 10 (text, labels; bold = overprinted one design pixel, sparing accents: see Text and the keyboard) and Jacquard 24 titles, drawn one bitmap pixel per design pixel and blown up to whole k x k blocks (no smoothing); FIXED faces (paper labels) are Terminess in both, so pages never change with the theme. DotGothic16 is the Japanese fallback for kana and kanji in both themes | canvas |
| paper.h/.c | page backgrounds (rules, staves); a kind it does not know draws blank ("Newer paper") | canvas |
| brush.h/.c | tool params, pressure/tilt mapping, deterministic dab renderer, smoother | canvas |
| page.h/.c | Stroke, Page, hit-test, page render, thumbnail | brush, paper |
| history.h/.c | per-page undo/redo with stroke ownership | page |
| store.h/.c | notebooks on disk, page files (docs/FORMAT.md), settings ini, thumbnails | page, brush |
| power.h/.c | the power key (press, release, 4 s hold) and the power service's state, as pure logic | input |
| fbcheck.h/.c | framebuffer readback at 8 and 32 bpp, refresh health, the dpi choice (pure) | - |
| ui.h/.c | widgets (button, slider, sheet, toast, hit lists) in two themes; `ui_frame` draws any box in the theme's shape (rounded, or cut corners via `canvas_chamfer_rect`), plus gothic ornaments (rules, arch frieze, quatrefoil); icons are Terminess Nerd Font glyphs | canvas, font |
| keyboard.h/.c | on-screen keyboard modal (rename / name a notebook): UTF-8, a letters page, a symbols page and an accents page | ui |
| qr.h/.c | QR codes as whole-pixel modules (the Share screen's address), with third_party/qrcodegen | canvas |
| app.h/.c | App struct, main loop glue, dirty-rect + refresh accumulation, screen switch, toasts, power button and sleep | all screens |
| httpd.h/.c, web/studio.* | share server (pages and fonts in-process, renders in a forked child) and the browser's Effects studio | export, store |
| status.rs | (the Rust build only) the clock and battery corner: a small indicator in the top left, painted over the screen for each refresh like a toast; its tap zone, its refreshes at the minute and on a battery change, held back while the pen is near, its battery reading (the kernel's power supply, else the power service) | app, ui, light |
| share.c | the Share screen: the QR code, the addresses, its own layout check; the server answers its routes only while it is open. Also Live view's pairing card | app, httpd, qr |
| live.h/.c, web/live.* | Live view: the shared copy of the screen, its 64 px tile marks, the viewer children that stream the tiles as PNGs; the pen sample ring and the pen viewer children (fast ink), the presented watermark; the browser's viewer | canvas, input |
| pair.h/.c | one-use pairing codes and QR tokens, and the browser sessions they give (memory only) | - |
| library.h/.c | library screen, new-notebook sheet (paper picker), rename/delete, Settings (Language among them) | app, store, ui, keyboard |
| editor.h/.c | the notebook editor, live ink, eraser, floating panel, page nav, autosave, read-only pages | app, page, history, store |
| pensettings.h/.c | per-tool sensitivity screen: sliders, curve graph, live readout, test pad | app, brush, ui |
| calibrate.h/.c, calib_fit.h/.c | pen + touch calibration (tap crosshairs); the fit, and scaling a calibration to another panel (`calib_to_panel`) | app, input |
| display.h + display_fbink.c | Kindle e-ink output through FBInk, the screen guard's readback, refresh health, live ink and the color panel's wait | FBInk, fbcheck |
| input.h + input_evdev.c | Kindle pen/touch/power evdev input, EVIOCGRAB, calibration mapping, the power service watcher | linux, power, pensync |
| pensync.h/.c | the pen after the kernel dropped its events (the tail's frames in order, never the present position first) and samples' kernel times, as pure logic | - |
| light.h + light_kindle.c | front light and the power service through lipc (sleep request, state, preventScreenSaver) | lipc |
| sim_sdl.c | desktop simulator implementing display.h + input.h (+ headless script mode with expect checks) | SDL3 (window build only) |
| main.c | parse env/args, startup diagnostics, open display+input, app loop, screen guard | everything |

## Rendering + refresh model

- The editor's `page_canvas` holds the rendered page (paper + ink) at the notebook's page size,
  not the device's: `use_page_size`, as a notebook opens, makes it and the paper previews again
  when the size changes, and every page the editor reads comes through `load_page`, at that size.
  The view maps page to screen (zoom + pan): `view_reset` fits the page's width to the screen's
  (`zoom_default` = screen width / page width, 1.00 upright for a notebook made on this screen,
  1.07 for an 1860x2480 notebook on a 1986x2648 screen), `zoom_min` shows the whole page, and a
  pinch zooms up to 4x the fit. A page a little smaller than the screen (`page_near_view`: no
  larger on either axis, within 4% on both, not its size, such as an 1860x2480 page on a 1920x2560
  screen) rests at 100% instead, centred on whole pixels with the desk around it, which is its
  `zoom_min` too: a fit of a few percent would resample every stroke and the live ink, softer and
  a few percent larger than written, and at 100% `blit_canvas` copies the page 1:1. The sleep
  screen fits the page to the screen (`canvas_blit_fit`), whatever its size. `App.screen` is what
  the panel shows: the viewed page plus overlays (floating panel, modals). Overlays are re-drawn
  on top of the page whenever a region is recomposed.
- Off 100% the view samples the page canvas with a two-tap bilinear (`blit_canvas`), and the panel
  then cuts each gray to its 16. Below 100% (to half), a paper of rulings is drawn at the screen's
  scale instead (issue #308, `blit_canvas_ruled`): the six ruled kinds, sheet music, graph, the cross
  grid, Seyes, Cornell, the grand staff, the guitar and bass tabs and the custom music layouts
  (`paper_view_draws`). `paper_render_view` draws the paper over the rect, every line on whole screen
  pixels as wide and as gray as on the page, placed by one rounding of its page coordinates (a
  barline's end and a cross's arms placed from the line they meet, so they still meet it), and the
  marks some carry (Cornell's labels, the clefs, "TAB", the braces) at the view's scale. The page's
  ink is sampled over it (`blit_over_paper`). A screen pixel whose taps hold the paper alone (the page
  canvas equal to `s.paper`, the paper alone at page size, which the first such frame makes:
  `view_rules`) keeps the drawn paper. One with ink takes each tap as that ink would show over the
  drawn paper (ink darkens toward its gray: a tap darker than its paper is ink of the darkest gray
  among the taps over part of the pixel), mixed with the bilinear's weights and rounding, so ink over
  paper that is white in both comes out exactly as before. Each page row is compared with its paper
  32 bytes at a time, so the paper costs next to nothing; ink over white paper is `blit_canvas`'s
  pixel straight away (in a row with ink over a quarter of it, from its rows interpolated as
  `blit_canvas` does), and only the pixels near a ruling are worked out one by one. Sampled with the
  page, each line fell at its own fraction of a pixel: at 0.75 (the whole page sideways) Seyes's inner
  lines came out in four shapes, the heaviest a third darker than the lightest on the 16 grays. The
  Links bar's preview of another page on the open page's paper is drawn the same way
  (`peek_rules`). With Ink edges at Solid (2.3, #320) a solid stroke shows in these views as in every
  scaled one, black or not at all, over the lines as drawn here (the settle with Ink edges at Solid,
  below). The 100% view, zooms of 100% and more, a pinch's fast frames, the dots, isometric,
  hex and image papers (round marks, slanted lines and pictures, at fractions of a pixel on the page
  itself) are sampled from the page as before, and nothing drawn at page size (pages, exports,
  previews, kept drawings) changes.
- Screens never call display directly. They call `app_invalidate(app, rect, mode)` and the
  main loop calls `app_flush(app)` after draining all pending input events, so a burst of
  pen samples becomes one refresh.
- Refresh modes: `REFRESH_FAST` (DU, black/white, for live ink, ~188 ms measured, 294 ms cold), `REFRESH_UI`
  (GL16 partial, no flash, for UI and to settle the grays of a finished stroke),
  `REFRESH_FULL` (GC16 flashing, screen changes / a page turn at another view than the fitted one /
  every 30 UI refreshes), and in the Rust build `RefreshMode::Clean` (GC16 flashing over the given
  rect alone).
  Accumulating different modes keeps the strongest (FULL > CLEAN > UI > FAST).
- Refreshes nobody asked for (issue #280): a part of the screen that fills in by itself (`app_invalidate_filling`:
  Files' Covers tiles, a package's picture) or redraws when its time comes (`app_invalidate_unasked`: a widget
  frame's timed redraw) is a UI refresh like any other, and `app_flush` tells the platform so just before its
  present (`display_unasked`) when nothing that anything asked for is flushed with it and it was not promoted to
  the every-30th FULL. A platform that adds a cleaning flash of its own to large grayscale refreshes can leave it
  out for these, which arrive while nobody touches anything. The Kindle does nothing with it (its UI refreshes
  never flash), and the timed redraw counts toward the every-30th FULL, and becomes it, as any UI refresh.
- DU wear (issue #11, display.rs `DuWear`): DU turning a pixel from black to white leaves a faint trace
  of the black, and the GL16 settle after it does not reach that pixel (a partial update drives only the
  pixels whose value changed, and DU already wrote its final white). The toolbar drag's release cleans
  its whole trail with one Clean; the erasers and a dragged selection add the area they turned back to
  paper, and past a quarter of the screen the editor's tick sends one Clean of where it was at the next
  pause (as the settle waits: never under a stroke). Writing adds nothing (DU turning paper black leaves
  no trace that matters), and neither do pinch zoom frames, which settle without a flash by design.
- The desk (issue #430, editor.rs `desk_px`): a view that does not fill the screen shows the desk around the page
  (a landscape page upright, an upright page sideways, zoomed out or a little smaller than the screen, a pinch's
  frames). It was a flat gray, 205. On the panel a mid gray comes out a shade lighter or darker by the waveform that
  drew it last: the page's flashing refresh (GC16) drew the desk one shade, and a grays refresh (GL16) that drew it
  back after something stood on it (the toolbar dragged, folded or moved, a menu, a card or a toast gone, a pinch's
  fast frames) a lighter one. A vertical drag of the toolbar redrew its trail, its own column, in grays at the
  release, and left a strip of its width above and below it (the owner, 2.4.0-beta.1). On white paper nothing shows:
  white comes out the same under every waveform. So the desk is pure black and white now: an ordered dither, one
  black pixel at the even column of an even row in each 2x2 cell, a quarter black, a light gray near the old one.
  Black and white come out the same under every waveform (DU draws them as GC16 does), so no refresh can leave a
  strip of another shade, and nothing flashes for it: the pinch still settles without a flash, and the toolbar's drag
  release is still a grays refresh. A flash of the desk given back after each grays refresh (a Clean per piece of
  the desk) was built first and dropped for this (the owner: "no flashes first"). The dither is fixed to the screen's
  pixels, not the page's, so it holds still while the page pans or a pinch scales it, and a rect drawn again fits
  the desk around it. The finest regular pattern at that level (a period of 2 pixels) shows no texture of its own at
  300 dpi. Live view streams the screen's pixels, the dither with them: a browser that shows the frame smaller
  averages it (live.js areaAverage) to a gray, with a faint beat at some sizes. Exports never draw the desk (they
  draw pages). The simulator keeps the waveform that last drove each pixel (`display.waves`) and counts a rect's
  pixels off the dither (`display.desk`, docs/SIM.md).
- Live stroke: each pen sample batch renders new dabs into page_canvas, recomposes the dirty
  rect, FAST refresh. On pen-up: UI refresh of the stroke bbox so pencil grays come back. A
  press on the panel before that settle settles first, so Undo and Clear answer at once.
- The settle with Ink edges at Solid (2.3, #320; editor.rs `settle_solid`): the solid pens' strokes hold only
  black where they changed the page (Brush model, below), so their live frames already put on the panel what the
  page holds. The settle composes its rect as ever, then asks the display for the part of it the panel shows at
  another level (value >> 4) than the screen holds now (`display_settle_area`), lighter pixels as well as darker
  ones (a shape snapped, an undo, the lasso and erasing take ink away), padded by 3 px (`SETTLE_MARGIN`), and
  refreshes only that in grays, or nothing at all: a solid word on any paper settles with no refresh. That holds
  in a view that is not 1:1 too (zoomed, or a page fitted sideways), which compose scales: with Solid, a screen
  pixel whose page pixels include a solid stroke's black (0 where the page's paper is not) is black where that ink
  has half its weight or more, else what the same view shows with the stroke absent (editor.rs `solid_px`, one
  rule and one pass, `solid_edges`, for both ways a view is drawn). The sampled view takes the blend with the
  ink's pixels taken as their paper (`blit_solid_edges`). A view that draws a paper of rulings at the screen's
  scale (issue #308, above) takes what is left of the taps over the paper it drew, which is that paper itself
  where nothing else is written, so each line stays whole and even up to the stroke and under its edge
  (`blit_canvas_ruled`: the answers are worked out over the drawn paper, before the ink is sampled over it, and
  put over the result; a byte kept for each pixel that reads such ink). So over its paper a solid stroke changes
  screen pixels only to black there as well, and the frames drawn while writing are the frame the settle
  composes. Beside other ink (pencil, charcoal, a highlight, a pen given grain, drawn before the stroke or after
  it) the paper is not taken for the ink alone: where the ink has less than half the weight and one of the four
  page pixels with any weight is neither such ink nor its own paper, the pixel is the darker of the view's own,
  which counts the ink as it is, and the view without the stroke (taking only the paper there left a pale outline
  along the stroke). In the sampled view that is always the bilinear blend, which counts the ink as black. The
  ruled view's own sampling can be the lighter of the two: it takes the darkest ink among a pixel's page pixels,
  there the stroke's black, as the gray of all of them, and lays the others over the paper it drew by that. The
  page does not keep what a solid stroke covers, so where the four show only the ink and paper, other ink the
  stroke covered there shows as paper, lighter than without the stroke (and in the ruled view some pixels beside
  other ink, whose sampling the covered ink would have changed, come out lighter or darker): a few pixels a view
  on a written page, more over dense layers of ink, zoomed in, and where the stroke meets black of the paper's own
  (a PDF page's text, a template's lines) under a highlight or pencil, as that black counts as paper. In the
  sampled view such a pixel is lighter by about half the covered ink's darkness at most (the covered pixel weighs
  less than half); in the ruled view by up to all of it, where the view without the stroke shows the covered ink
  at its own gray over a line (`rules_tap`) and the pass gives the paper drawn. So the settle of a solid stroke that crosses other ink in such a view may send a small
  refresh, of the grays beside it. A view at 100% on whole pixels copies the page (a
  page of the screen's size scrolled, or one a little smaller at rest, issue #303) and has no such pass: nothing
  is blended there, and the desk comes right up to the page (`view_copies`). The Links bar's view of another page
  follows the same rule, ruled or sampled, where the open page's paper alone is that page's paper too
  (`peek_paper`: it tells a solid stroke's black from the paper's own), so the page shows there as it will once
  it is open; a page on another paper is sampled with no pass, since no paper of its own is kept for it. Only the
  settle's rect is judged; anything else due goes out as it would. The settle follows the flush of the stroke's
  own live frames, by order and not by time: the loop handles a batch of input, ticks, then flushes, so a tick
  that comes to the pen's leaving 150 ms late finds the settle due while the stroke's last frames still wait for
  the flush. While a refresh waits where the settle's rect is on screen, the tick leaves the settle due (editor.rs
  `settle_waits_for_flush`); the flush sends the frames, and the next tick settles against a panel that has them.
  Nothing is flushed from the tick; refreshes waiting elsewhere hold the settle back one pass at most (what waits
  for the flush is one rect, which two of them can stretch across the stroke); and a settle an action forces
  (Undo, a tap on the toolbar) is taken at once. The display's contract (display.rs): a platform answers the whole
  rect unless it knows what it last gave the panel at every pixel of it, so one that keeps no record (the
  default), or whose last frames may not all have reached the panel as written (a refresh refused or failed, a
  rotation or inversion since, until a whole grayscale frame; a colour panel, whose live frames are not waited
  for), refreshes all of it as before; one with a pen mode leaves it when it answers empty, as the grayscale
  refresh would have (the status bar waits for it). display_fbink.rs answers from `g_shown`, the RAM shadow of the
  bytes written to the framebuffer, row by row as `copy_row` writes them (`fbpack_level_span`); the simulator from
  its panel. With Smooth the settle is the UI refresh of its whole rect, as before.
- The Kindle display keeps the previous logical frame in physical order (+4.6 MB at 1860x2480).
  `fbpack_row` dithers only changed pixels for a FAST refresh. Unchanged gray image paper stays
  gray in the framebuffer, which DU leaves alone; earlier dithered ink stays as it was until the
  grayscale settle. This avoids turning the paper around a stroke into black and white dots.
  Inversion or rotation invalidates the cache until a whole grayscale frame is copied. If the
  cache allocation fails, live drawing falls back to dithering the whole rectangle.
- Live ink and color panels: a color panel's driver reads the framebuffer for an update some time
  after it was sent, in tiles, so pixels changed again before then show half old, striped. On a
  color panel at 32 bpp (FBInk's `has_color_panel`) display_fbink.c therefore waits after every
  FAST refresh that is not live ink until the driver has read it (`MXCFB_WAIT_FOR_MDP_COMPLETION`,
  as KOReader does; a driver that refuses, or takes over a second, is not asked again that
  session). Live ink never waits, so pen reading never stalls: a stroke's frames only add ink the
  next one sends again, and erasing ends with a grayscale refresh of all it erased. Screens mark
  it with `display_live_ink(bool)` around every pen stroke (writing, erasing, the pen feel pad,
  the calibration's check line); `display_pen_mode(bool)`, the editor's ink only, marks live ink
  and asks for MTK pen mode too. Which FAST refreshes count is one rule in display.h (`LiveInk`,
  `live_ink_mark`, `live_ink_frame`: those sent while a stroke is drawn, and the first within 100
  ms of its end), shared by display_fbink.c and sim_sdl.c, which reports it to scripts
  (`display.last_fast`). A new display.h backend must define `display_live_ink`.
- Toasts are never stored in `App.screen`: `app_flush` overlays one just for the refresh and puts
  the pixels under it straight back (while Live view is on it draws the toast again, with alpha, for
  the browser: Live view, below). `App.toast_floor` keeps them clear of a screen's controls:
  a screen that keeps the bottom for controls sets it as it draws, and toasts sit above it. The
  Library sets it in `redraw` for an open sheet: the keyboard's top, or else the top of the
  control just under the first band of a toast's height that is clear of the sheet's controls,
  found going up from the toast's usual place (for Custom music, only that sheet's own controls
  count). The Pages view sets it to its bottom row of buttons, or to its keyboard's top while the
  keyboard is up. `app_switch` clears the floor, and a toast already up moves at the next flush
  (`toast_follow`).
- The clock and battery corner (status.rs, the Rust build only) is the third overlay, after the
  Live view chip and before the toast: `app_flush` paints it over `App.screen` when a refresh reaches
  its rect (widening the refresh to hold it whole), presents, and puts the pixels under it back, so
  it is never in a page, an export, a thumbnail, a sleep screen (`app_sleep` presents `App.screen`
  as it is) or a Live view frame (`live_push` comes before it). It is on the notebook page only
  (`wanted`: the setting is on, the editor is the screen and `editor_page_in_front` says no sheet, menu,
  bar, keyboard or Pages view is over the page); `status_tick` takes it down where it is when that stops
  being so, in a refresh of its own rect. It sits in the corner `status_corner` names, a box of the time, a
  battery in pixel art (units a tenth of the text's height: an outline with notched corners, a terminal, a
  bar of up to 12 lit columns, a bolt on a white halo while it charges) and the percent. Its own refreshes
  are one small GL16 of its rect, and of what it covered when its box shrinks, moves or it goes, each a
  refresh of its own (two corners are never one refresh across the screen: `pending` is a few rects, joined
  only where they touch): at each minute and when the battery or its charging changes (`status_tick`), and
  when it is turned on or off, resized or moved. They go through `display_present` with no wait of any
  kind, and a flush that has none of its own carries them (`status_flush`), which then writes the setting
  that changed (a save waits for the storage twice, so it follows the refresh). They are held back while
  the pen is near (any pen event until `IN_PEN_LEAVE`, or until a finger the touch panel lets through: that
  is never the pen's hand), a stroke or another gesture is in progress (`editor_busy`), or the driver is in
  pen mode (`display_pen_mode_on`: it stays so past a stroke until a grayscale refresh is due or, with
  Ink edges at Solid, a pause after writing sends nothing, and either waits for the pen's last frame,
  so a refresh of the corner must not be the one that ends it). Taking it down is not held back by the pen merely being near: a sheet opened under the pen
  must not keep the corner over the sheet. A finger tap in the 14 mm corner square, or on the box's place with 4 mm around it (shown or
  not: `status_hit`), turns it on and off: decided at the lift, with the
  finger down in the zone, on no control (`editor_control_at`: the panel, or a link, but
  not one of your own in the corner; a document link in the corner is a control: D7a, taps follow document links), lifted in the square (or within 5 mm of where it landed) and under 800 ms, whatever the fingertip did between (the path is not asked: a hard press drifts); every decision is one `grimoire.log` line; the screen
  sees the touch as ever, and the corner only watches (`status_tapped` tells it at the lift, so no link is
  followed). `display_skip_status` leaves its rect out of the screen guard, as `display_skip_overlay` does
  the chip's.
- Live view's chip (`live_chip`, `live_chip_sync`) is the second: on a notebook page it is beside the
  editor's panel (`editor_live_chip`: left of it, level with its header, or right where the panel is at the
  screen's left edge) and follows it, with none while a menu is in front; on the other screens it is in
  the top right corner. A flush moves it (the pixels it left come back from `App.screen`).
- The panel is under every menu (`compose`: the page, the areas, the panel, then `draw_menus`: Paper,
  Templates, Display, Custom music, the tool picker, Find with its keyboard and the Links bar). What draws
  the panel alone (a tool picked, the panel dragged, folded or fitted, a settle) goes through
  `draw_panel_over`, which draws the menus over the part they cover again; `compose` draws the menus over the
  whole panel, not only over the rect it was asked for. The Pages view covers the screen and the panel is
  not drawn on it. Live view's browser layer of the panel (`editor_live_panel`) stays where the panel is
  while any of the menus is up, holding the screen there with the menu's part over it (Live view, below);
  it is empty under the Pages view, the Graph and the notebooks' browser.
- Display safety (main.c, display_fbink.c): the screen guard reads the framebuffer back (8 and
  32 bpp) and repaints what another process drew; after 10 repaints in a row it turns itself off.
  If the first frame and the next 4 refreshes all fail (`display_broken`, retried once a second),
  Grimoire exits with status 1 so the launcher gives the Kindle its screen back. docs/KINDLE.md has
  the log lines.

## Brush model (deterministic)

- Stored stroke = tool + a SNAPSHOT of its ToolParams + seed + points (already smoothed).
  Retuning a tool never changes old strokes.
- Rendering stamps dabs along the polyline at a spacing of max(0.5px, 0.15*radius) with
  carried remainder. Incremental (live) and full re-render use the same `brush_add`
  iterator, so a re-render is pixel-identical to what was drawn live.
- Pressure: raw 0..1 -> floor/ceiling window -> ^gamma -> 0..1. Tilt: angle from vertical
  (from tilt_x/tilt_y degrees) -> threshold/max window -> 0..1.
  width = lerp(size_min, size_max, p) * (1 + tilt_size * t);
  opacity = lerp(opacity_min, opacity_max, p) * (1 - tilt_opacity * t).
- Grain: a fixed paper-tooth noise field over absolute page coordinates. A dab's coverage
  at a pixel is multiplied by a tooth factor; light pressure shows more tooth. Pencil high,
  mechanical lower, ballpoint ~0.
- Nibs: the fountain pen stamps an ellipse at a fixed 40 degrees (4.5:1). The calligraphy pen
  stamps a flat square-cut nib (a superellipse, about 8:1) whose broad edge sits at 90 degrees
  to the pen's lean, read from tilt_x/tilt_y in the page frame (input_evdev.c turns the
  digitizer's tilt like positions: calib_tilt). Below its tilt window the lean is not trusted
  and the nib blends to the default 45 degrees (a right hand leaning bottom right); along the
  stroke the orientation is smoothed over ~1.5 mm, as part of the deterministic brush state.
- Charcoal: the graphite path with the tooth sampled at twice the scale (clumps), a rougher
  and softer edge, less valley filling at full pressure, and loose specks up to 0.4 r past the
  edge, hashed on page position and the stroke seed. brush_max_radius accounts for all of it.
- Blend: "deposit" darkens only: dst = dst - (dst - ink) * a, applied per dab.
- A still pen (2.4, the owner's ruling of 2026-12-08: "only the pooling tools and the Spray build up while the pen
  stands still"; brush.rs `DWELL_*`): a pen held still is never quite still, its samples wandering a few tenths of a
  pixel, and the walk lays a dab every spacing of the way they wander, each on the spot before it. Through
  2.4.0-beta.1 a held pen darkened and spread for as long as it stood: charcoal at 2 mm, its samples wandering half a
  pixel 200 times a second, laid 60 dabs a second, four times the touch's ink in 3 s (ten times leaning), and a
  pencil, a highlighter, a calligraphy pen alike. So `brush_add` keeps where the pen came to stand and how far its
  samples have wandered within `dwell_r` of it (`DWELL_R` x the dab's radius across the nib, never under
  `DWELL_R_MIN_MM`): the first `DWELL_WALK` x `dwell_r` of that is drawn as ever, and past it no dab is laid until the
  pen leaves the circle; the way then starts again from the last dab laid, so the line has no gap. A spot comes out
  about as dark as one pass of the line, and a later pass over it builds up as any pass does. A pen that moves leaves
  the circle within a `dwell_r` of way (about three where it turns straight back), so no moving stroke draws
  otherwise: the owner's own strokes draw byte for byte as before except where the pen stood. The rule follows the
  points alone, so live, replayed, in tiles and in pieces agree. Every pen but the wet Ink pen (whose pool is as it
  was), the Spray (whose blots come with time) and erase strokes; the marker's real ink takes it too, its pool its
  time's alone. Strokes saved before draw a still spot as one pass now, not as the blot they drew.
- One stroke, one tone (2.4, the owner's ruling of 2026-12-08: "shader tool and highlighter should be exempt for now
  from the self stroke - crossing behavior"; brush.rs `brush_one_pass`, `PASS_*`): a highlighter stroke, every tip,
  never darkens itself where it crosses itself, loops or goes back and forth over a word, in Smooth, in dots and in
  exports. Its dabs compose within a pass as every pen's do (each the spacing-compensated share), and a pixel is the
  darkest of the stroke's passes over it, each composed from the pixel before the stroke, never one over another. A
  pass is a run of dabs that reach the pixel one after another along one leg of the way: `PASS_GAP` (4) dabs that miss
  it end it (a loop, a crossing, a zigzag's next leg), and so does the way turning back on itself, more than 120
  degrees from where it was going over the last half radius (`pass_turn`; a wide tip never leaves the pixels at a
  turn, so the gap alone would compose the turn twice). Each pixel's word beside the stroke's `SolidShadow` (16 KB for
  each 64 px tile the stroke reaches, gone with the stroke's brush) holds the pixel before the stroke, the leg and the
  last dab's number, so it follows the points alone: live, replayed, in tiles and in compaction's pieces (which carry
  the brush as it stood) agree. Separate strokes still build up where they overlap, and so do the pieces of a lasso
  cut where the cut parts two passes (`stroke_cuttable`). Against 2.3.1: a stroke whose dabs never come back to a
  pixel draws byte for byte as before; a crossing, a loop and the inside of a sharp turn (which a round tip leaves and
  reaches again) are the tone of one pass where 2.3.1 composed two; back and forth along a line, at least three
  quarters of the darkening the way back gave is gone (all of it with the round tip; the edge's stripes, a dab's
  spacing apart, fall elsewhere on the way back). The Shader's wash takes the most any dab of its stroke gives a
  pixel, so it never darkens itself either (Wash, below).
- The marker's real ink (2.4, `TIP_MARKER_INK`, its tip for new strokes; the owner's rulings of 2026-12-08: "a larger
  size range and different median", "dark enough with slight pooling", and the solid line picked): 2.3's marker line,
  a solid black line drawn as the marker's first tip draws it, with a slight pool where the pen rests. It is a solid
  pen as the first tip is (`brush_ink_solid`): pure black with hard edges where Ink edges says Solid, the default, and
  never screened into dots at its darkness, with Gray ink at Dots or at Smooth; with Ink edges at Smooth and in
  exports its edge is 2.3's soft one. A quick stroke draws byte for byte as the first tip draws it. The pool is slight:
  a full one is `MARKER_POOL_GROW` (0.3) wider, a still pen's grows for `MARKER_POOL_MS` (360 ms) to
  `MARKER_POOL_MOST` (0.6) of one and stops, and a slow hand darkens it by at most `MARKER_SLOW_MOST` (0.4) of one.
  Defaults 0.9 to 1.2 mm with the pressure, opacity 0.90 to 0.98, no grain; its quick sizes 0.5, 0.8, 1.2, 2.0 and
  3.5 mm. 2.4's test builds drew the same variant (1 in page files) otherwise, a stippled gray body pooling to near
  black and then a dark core with a soft edge; its strokes draw as the solid line since (the owner's ruling of
  2026-12-08, "Reuse the 2.4 type"), and a version before 2.4 draws them with its marker's first tip, the same line
  without the pool.
- Ink edges (2.3, #320; Settings > Pen, settings.ini `ink_edges`): Smooth draws as above, as every version before
  2.3 did. Solid, the default (#329), draws the solid pens' strokes in pure black with hard edges. The rule is
  one function, brush.rs `brush_ink_solid`: ink with no graphite (not the pencils or charcoal), untextured (no
  more grain than the marker's own 0.15,
  `SOLID_GRAIN_MOST`, and no Tilt lightens), no colour of a palette (a stroke's ext[0] 0), and a darkest ink of
  black or a dark gray (`255 - (255 - ink) * max(opacity_min, opacity_max) <= 64`): at the defaults the
  ballpoint, fineliner, Ink pen, fountain pen, marker and calligraphy pen, never the highlighter, the Shader, the eraser
  or an erase stroke, nor a pen given grain or tilt shading in Pen feel (it draws as with Smooth). Since 2.4 (#418) the
  rule first asks the per-stroke gate it shares with Gray ink (`brush_ink_ruled`, below), which also leaves out pixel
  art's cells. A solid stroke keeps its Smooth deposit in a shadow of the pixels it touches (`SolidShadow`, tiles of
  64 px copied from the canvas as the stroke first reaches them), by the deposit's very arithmetic, and a pixel
  of the canvas becomes 0 once that is 16 (`SOLID_STEP`) or more below what the pixel was before the stroke;
  every other pixel keeps its value, so nothing is lightened and a pencil line or a highlight beside the stroke
  stays as it was. Erase strokes at Solid restore such black whole or not at all (Erase strokes, below). Drawn
  live sample by sample or replayed, whole, in tiles, from a paste's first stroke or in compaction's pieces
  (which share the stroke's shadow), the pixels are the same. The setting is read where a
  brush begins (`brush_begin`, page.rs `stroke_brush_begin`, a thread-local `ink_edges()` that app_init and the
  row set; Smooth until app_init sets it from settings.ini, before the first screen is drawn and before any
  background job is forked, each child starting with the main thread's, so a test that draws without settings
  draws at Smooth), so every picture on the screen follows it: the live frames, the settled page, a page drawn
  whole, undo, the lasso, the Pages view, previews, cards and Live view. Exports draw inside
  `ink_edges_as(InkEdges::Smooth, ..)` (export.rs `render_page_links`, which every PDF, PNG, share and mirror
  page comes through, and a page made into a template's picture); grimoire-export never sets it. The renderer's
  fingerprint is Smooth's whatever the setting (`page_ink_fingerprint` draws in the Smooth scope); Solid's is
  `page_render_fingerprint_for(InkEdges::Solid)`: Smooth's with two pages drawn Solid folded in, the ink page and
  a second one (`page_solid_fingerprint_page`) with white ink and the eraser over a solid line, a marker given
  grain past the limit and a ballpoint given Tilt lightens, so a later change of the rule's answer for grain or
  tilt, or of how erasing draws at Solid, moves it. The stamps of the screen's pictures (store.rs
  `preview_stamp`, `render_tag`) name the one of the setting they were drawn under, so a kept drawing, a
  preview or a card of the other setting is drawn again once, each when it is next used: a kept drawing as its
  page opens, a preview as the Pages view shows it, and a notebook's card when the notebook is next opened and
  left (editor.rs `refresh_library_thumb`: the card's source, thumb.src, is no longer its page's as the stamp
  names it now), as the cards follow a paper drawn otherwise. Nothing runs per notebook when the setting
  changes, at a start or as the Library opens, so until then the Library shows a notebook's card as it was drawn
  under the other setting. A change made over an open notebook drops its undo patches and the pages kept in
  memory and draws its page again at once (editor.rs `editor_ink_edges_changed`).
- Wash (the Shader, 2.4, #400; brush.rs `stamp_wash`): a broad, soft, see-through gray for shading and tone. The
  screens offer the Shader as the highlighter's second tip (`HIGHLIGHTER_TIPS`, the highlighter's sizes card, Quick
  sizes); in memory it is a tool of its own (`TOOL_SHADER`): its strokes, its own Pen feel (`shader.*`), the pen in
  use. Each pixel a dab reaches goes toward what it was before the stroke began, darkened by a share: `was - was * a`
  (the deposit with an ink of 0, a multiply), where `a` is the dab's opacity times a smoothstep across the outer half
  of its radius (the soft edge) and the paper's tooth when the stroke has grain. The pixel keeps the darker of what it
  holds and that, so a stroke that goes back over itself never darkens itself (the owner's ruling of 2026-12-08:
  "shader tool and highlighter should be exempt for now from the self stroke - crossing behavior"; the "before" is the
  stroke's own `SolidShadow`, its 64 px tiles copied from the canvas as the stroke first reaches them, only read),
  while a second stroke over the first multiplies again: two passes give about `255 * (1 - a)^2`, and black under the
  wash stays black. The result lands on the panel's 16 grays (multiples of 17): the 8x8 ordered dither (`halftone_at`)
  picks one of the two nearest levels at each pixel, so a wash has no bands on e-ink and its pattern is fixed to the
  page. Taking the darker of the two does not depend on the order the dabs come in, so the wash is the same live,
  replayed, whole, in tiles, in compaction's pieces and from either half of a stroke. Defaults: 4.0 to 5.6 mm with the
  pressure, opacity 0.24 to 0.32 (a pass about 190 light and 174 pressed on white, a quarter to a third of the way to
  black), up to 1.5x as wide on its side, no grain. Never Solid (`brush_ink_solid`); with
  Gray ink at Dots its wash is dots (Gray ink, below). The lasso judges a Shader stroke whole (`stroke_cuttable`): its
  pieces would be strokes of their own, which darken each other where they meet. Its round tip keeps its variant when
  turned. White ink with the Shader is the highlighter's white (its texture and tip: an erase stroke records a texture
  by page tool id, FORMAT.md); a soft round white wash waits for the owner (docs/BACKLOG.md).
- Gray ink (2.4, #418; Settings > Pen, the row after Ink edges, settings.ini `gray_ink`): Dots, the default (a fresh
  install and an update alike: a settings.ini without the line reads as Dots), or Smooth, every stroke as 2.3 drew it.
  With Dots every stroke Ink edges does not draw Solid lands on the page as black dots, with no second pass: its live
  frames already put on the panel what the page holds, and the pause after writing sends nothing (the settle is judged
  against the panel's record, editor.rs `settle_solid`, as with Ink edges at Solid; the probe `editor.settles_quiet`
  counts it). The owner's rulings (2026-12-07): every stroke in dots but ink feel's ("dot feel on everything that's not
  ink feel"), overlaps that build up darker ("let overlaps build up darker"), and the option kept.
  - Which strokes: one per-stroke gate for both settings, brush.rs `brush_ink_ruled(t, tip, colour, rule)`, its
    exclusions written there alone. Under both settings it leaves to Smooth the eraser and erase strokes (they restore,
    below), a tool this build does not know, a colour of a palette (a stroke's ext[0] not 0), and pixel art's cells
    (`brush_cells`: the ballpoint's tip variant 1, #406, exact grays by design, and their white runs, which are erase
    strokes; the one place either setting leaves them out, page.rs `stroke_ruled`). Under Dots alone it leaves out ink
    feel (`brush_ink_feel`): the Ink pen's wet tip (`TIP_INK_PEN_WET`, the fineliner's variant 2 in files,
    `TIP_FINELINER_INK_WET`, #388) and the Spray, every pattern (the marker's variants 2 to 6 in files), its blots its
    own dots already. Those draw as Smooth does; Ink edges keeps its own rule for them (the wet Ink pen Solid at the
    defaults, the Spray never). Dots's rule, `brush_ink_dots`, is every stroke the gate takes for Dots that
    `brush_ink_solid` does not: at the defaults the pencils, charcoal, the highlighter (every tip) and the Shader, and
    any pen turned down to a light gray or given grain or Tilt lightens. A solid pen's stroke follows Ink edges alone,
    Solid at the defaults: the marker among them, either tip (its real ink, `TIP_MARKER_INK`, variant 1 in page files,
    is 2.3's solid line with a slight pool since the owner's rulings of 2026-12-08, never dots at its darkness; its
    pool, `brush_pools`, says what pools and is not the gate).
  - The dither: an 8x8 ordered dither indexed by page pixel (x mod 8, y mod 8), each stroke its own of seven screens
    (brush.rs `DOTS_SCREENS`; the first is `HALFTONE`, the table of the Spray's halftone, the Shader's levels and page.rs
    `OPACITY_DITHER`). A dotted stroke is the solid deposit with a threshold per pixel: it keeps its Smooth values in
    its `SolidShadow`, and a pixel that was `was` before the stroke becomes 0 once its Smooth value `sm` is at or below
    `(b + 0.5) / 64` of `was`, b its screen's entry there (`sm * 128 <= (2b + 1) * was`, `dots_black`); every other
    pixel keeps its value.
    Over white the share of black pixels is the share of the way Smooth went toward black; over a ruled line or a
    picture, the share of the way from that gray, so a stroke darkens a line no more than Smooth would. A pixel the
    stroke leaves as it was is never black. The Shader judges its wash's gray before its 16 panel grays (`stamp_wash`):
    those levels are a dither of their own on the page's screen, and the dots would keep only their steps. So a wash's
    share of black is its coverage, a light one sparse dots, a firmer one denser.
  - Overlaps (the owner's ruling of 2026-12-07, "let overlaps build up darker"): with one screen for every stroke, a
    second stroke of a gray over the first met the same threshold at each pixel and added no dot, where Smooth darkens.
    Each screen is made as `HALFTONE` is, each of an entry's six bits the parity of some of the bits of (x mod 8,
    y mod 8) (`DOTS_SCREEN_FORMS`), so every entry comes once a tile and a stroke alone has the share of black it had;
    and any two screens are independent in their upper three bits (in a tile the 64 pixels give each pair of eighths
    once). So two strokes of a gray s on two screens leave 1 - (1 - s)^2 of the pixels black where they cross, Smooth's
    composite, exactly at every eighth and within 0.06 at every level (test_gray_ink: 0.468 for Smooth's 0.447 at 30%,
    0.698 for 0.673 at 50%), and a second Shader pass darkens as Smooth's does. Seven is as many as such a set goes
    before its screens turn into stripes (the six besides `HALFTONE` are dispersed: below half black, a quarter of
    their dots at most touch another on average). Two strokes on the same screen, one pair in seven, cross as one
    stroke, as every pair did before. A stroke over itself is as before: its own Smooth values in its own screen.
  - Which screen (`dots_screen`): a hash of the stroke's seed alone, set where its brush begins (`brush_begin`, in
    `BrushState::screen`). The page file keeps the seed byte for byte, and nothing changes it when other strokes are
    added, deleted, undone or compacted (never the stroke's index). So the screen is the same live and replayed, whole,
    in tiles, in compaction's pieces (whose brushes carry it), read back from the file and after an undo, and deleting
    a stroke leaves every other stroke's dots as they were. The exact-area lasso's pieces keep their stroke's seed, so
    a piece left where it was keeps the stroke's dots (a screen taken from the stroke's first sample as well would give
    a piece after the first a screen of its own, and its dots would move when its page was next drawn from the file:
    test_gray_ink `dots_survive_the_lasso_cut`). Moved ink keeps its seed unless another stroke on the page has
    it, and pasted ink may get a fresh one: then it may take another screen, as it is drawn again there anyway. Strokes
    that share a seed share a screen: the pieces of one stroke, and the ink of a link drawn before 2.0.0-beta.6.
  - Zoom: the dots are fixed to page pixels at page resolution, and a view scales them as it scales any ink (at a
    zoom out, blit_view's `solid_edges` pass keeps a black page pixel black, as for Solid; at a zoom in each dot is a
    block). Regenerating the pattern per zoom would need each stroke's Smooth values at every view, which the page
    canvas does not keep, and every zoom or pan would draw the page's gray ink again; at page resolution the page
    canvas, kept drawings, previews, cards, undo patches, the lasso and replay hold the same pixels whatever the view,
    and a pan by any offset leaves each dot where it is on the page.
  - Strokes over strokes: a later stroke's "before" is the page as drawn, dots and all, so where an earlier stroke
    left a pixel as it was the later one meets the same threshold there: the same gray over itself adds no dots (two
    Shader passes, two pencil lines of one pressure crossing), where Smooth darkens. A darker stroke adds the dots of
    its own darker share.
  - Erasing: erase strokes restore a black pixel whole or not at all when either setting is on (`brush_set_erase`
    sets `solid`; Erase strokes, below): a dot takes its paper back once the restore in the stroke's shadow reaches
    `SOLID_STEP`, else stays 0. Erasing over dots leaves dots or paper, never a gray.
  - The same pixels every way: live sample by sample, replayed, whole, in tiles, from a paste's first stroke, moved
    strokes (drawn again at their new place, with the page's dots there), in compaction's pieces (which share the
    stroke's shadow). The setting is a thread-local beside Ink edges' (`gray_ink()`, `InkLook` for both), Smooth until
    app_init sets it from settings.ini; a change applies as Ink edges' does (`editor_ink_edges_changed`).
  - Exports draw Smooth under either value (`ink_look_as(InkLook::SMOOTH, ..)` in export.rs and for a template's
    picture). Each of the four looks has its renderer's fingerprint (page.rs `page_render_fingerprint_look`): Smooth
    with Smooth is `page_render_fingerprint` (test_golden's `K_RENDER_FINGERPRINT`, unchanged), Solid with Smooth is
    Ink edges' Solid one (unchanged), and each look with Dots its own, Ink edges' fingerprint folded with the ink page,
    Solid's second page and a third (`page_dots_fingerprint_page`: a pencil line, white ink along it, charcoal, a
    highlight, a Shader wash, a real-ink marker line and the precise eraser) drawn under it. The stamps of the screen's
    pictures name the look in force (`page_render_fingerprint_screen`), so kept drawings, previews and cards drawn
    under 2.3 are drawn again once, each when next used.
- The eraser removes whole strokes it touches, or with `eraser_mode` 1 (Precise) draws erase
  strokes (below), or with `eraser_mode` 2 (Area, 2.4) draws a loop and erases what it encloses at the
  lift, as the exact-area lasso's Delete does ("The eraser's Area mode", under Lasso select); one
  pen-down..up is ONE undo step. The eraser end of the pen (BTN_TOOL_RUBBER) and holding the side
  button (BTN_STYLUS) erase regardless of the selected tool.

## Erase strokes (the engine for white ink)

The page format has erase strokes from 1.1 on (docs/FORMAT.md, Erase strokes), and the renderer
draws them. White ink and the precise eraser make them.

- Stored like any stroke, with tool 3 (`TOOL_ERASER`, `stroke_is_erase`). The seed's top byte
  holds the texture, the drawing tool whose look it has + 1; 0 is the round hard tip, and so is any
  other byte (4, the eraser's own, or any value past this version's tools). The brush hashes only
  the low 24 bits (`erase_seed` makes such a seed).
  `stroke_render_tool` gives the tool whose look and reach it draws with, from the seed, so the
  reader, `scale_page` and the editor know its bbox before its first point. White ink keeps
  everything of its tool but the color: width, nib, grain, pressure and tilt.
- Blend: besides the darken-only deposit there is a lighten-only restore toward the paper under
  each pixel (`canvas_restore_px`), never past it; a pixel a dab covers fully (coverage 0.999 or
  more) lands exactly on the paper. An erase stroke replays in stroke order like any other, so it
  takes away ink drawn before it, keeps the paper's lines (rules, staves, grid, dots) and leaves
  later ink alone. With Ink edges at Solid (2.3, #320; Brush model) a solid stroke's black (0 where the paper
  is not) is restored whole or not at all, the mirror of the solid deposit: the restore Smooth would make goes
  into the stroke's shadow, and the pixel takes its paper exactly once that is 16 (`SOLID_STEP`) or more above
  0, else stays 0. So white ink or the precise eraser over solid ink leaves black or the paper, never a half
  restored gray rim; every other pixel is restored as with Smooth. With Gray ink at Dots (2.4, #418) erase strokes
  restore the same way, so erasing over dots leaves dots or the paper.
- The paper comes with the brush: `brush_set_erase` takes the paper under the canvas (NULL is
  white, right only for a canvas of ink alone). `stroke_brush_begin` starts a stroke's brush for
  drawing live and for a replay alike, so live drawing still equals re-rendering, as long as the
  live brush restores toward the same paper.
- `page_render_layers` with both layers copies the freshly drawn paper only where erase strokes
  reach into the region (the union of their bboxes there) and replays the erase strokes clipped to
  that copy; out of memory, it renders the region in two halves, each with a smaller copy (a
  single pixel restores toward white, logged once). Without the paper layer (the share studio's
  `?layer=ink`) erase strokes restore toward white. Never draw a page in two passes (the paper
  layer, then the ink layer over it on the same canvas): the ink layer restores toward white and
  would wipe the lines under every erase stroke. src/page.h says so.
- One write helper, `put_px`, serves ink and erase. The ink path keeps its own copy of the dab
  loop (`stamp_as` with a constant `erase` flag), with no erase test in its pixel loop. A round,
  grainless, full-opacity erase dab restores the core of each row in one pass (`restore_span`),
  byte for byte the per-pixel path's: tests/test_erase.c compares the two on 1500 random dabs and
  on whole pages (`g_brush_erase_spans` turns the fast path off). Erase dabs skip pixels already
  at their paper before working out coverage, which changes no byte and makes a scrub over an
  erased area cheap.
- `BrushState.restored`: the stroke has lightened a pixel of the canvas it drew on, that canvas
  only. Over ink that the page's darker lines hide, an erase stroke can leave the page as it was and
  still change the ink layer, so whether a stroke may go is `page_droppable`'s to say.
  `BrushState.dry`: dabs report the rect they would draw into and draw nothing, the brush moving on
  exactly as when it draws.
- The stroke eraser draws the page again only where the strokes it took off drew (2.0.0-rc.12,
  `page_render_tiles`, page.rs). A pixel is its paper and the dabs over it, one after another, so
  taking strokes off changes the page only under their dabs: `stroke_mark_tiles` marks the 16 px
  tiles their dabs reach (a dry run, `TileMask` in canvas.rs), and their boxes are drawn again only
  in those tiles, over the page canvas, which keeps every other pixel. The paper goes down a run of
  marked tiles at a time; a stroke whose box meets no marked tile is left out; a brush given the mask
  (`BrushState.mask`) skips a dab in no marked tile and draws the others a run at a time, each pixel
  as it would without the mask. tests/test_erase_tiles.rs compares it with fresh drawings on dense
  random pages; `editor.erase_tiles` counts the tiles. On the owner's 1,090-stroke page (Mac
  timings) the largest marker stroke, whose box is the whole page, draws 13 times faster, the longest
  charcoal stroke 7 times, a sweep of the eraser 2.6 to 4.4 times. Every dab that draws nothing (out
  of the clip or the mask) also skips the work only its pixels need (a powf or two), and the spacing
  takes the dab's own radius instead of a second `brush_dab`.
- Compaction, `page_droppable` (page.h): erased ink stays in the page file, in the strokes before
  the erase stroke, until something leaves it out. It marks the strokes that can go without
  changing a pixel of the page or of its ink layer: ink that later erase strokes restore entirely,
  and erase strokes that change nothing, each checked with those marked before it already left
  out. A stroke erased only in part stays whole. The strokes are cut into pieces of about 16 mm,
  each with a brush checkpoint and the rect its dabs reach (measured dry); the page as it is is
  drawn once, in 16 px blocks, where a check first needs it; each candidate is checked by drawing
  only its rects without it, and the check stops at the first difference. Erase strokes are checked
  only where they meet earlier ink not marked, and the ink layer only where the paper has marks.
  The marks are exactly those of the rule checked the slow way, stroke by stroke over the whole
  page (tests/test_erase.c, `compaction_is_the_rule`). It only reads the page (the editor's undo
  history holds pointers to its strokes): leave the marked strokes out of a copy. Never call it on
  the UI thread: on the device a heavily erased page can take tens of seconds, past the watchdog's
  15 s. Its read-only contract suits a forked child, as bgjob.c runs exports. On a page with a stroke
  Ink edges at Solid draws otherwise (page.rs `stroke_may_be_solid`) it checks under both settings,
  each with its own reference: a stroke goes only when that changes neither drawing (highlights bring a
  faint Smooth gray to the highlighter's own gray, as they bring the paper, and leave a solid black under
  them as it is), so the page reads the same after under either setting, whichever setting is in force
  when it runs (a page compacted under Smooth can keep a stroke only Solid shows). Such a page takes up to
  twice the time and twice the canvases (the page and its ink layer, per setting). Gray ink (2.4, #418) the same:
  a page with a stroke Dots draws otherwise (`stroke_may_be_dots`) is checked under each look it may be drawn with
  (`compact_looks`: Smooth, Solid, Dots, both), up to four times the time and the canvases.
- Memory: a render whose region erase strokes reach allocates a copy of the paper there, up to the
  region's size (4.6 MB for a whole 1860x2480 page, in an export's child too); `page_droppable`
  needs two page-size canvases (one on white paper), four on a page with a stroke Ink edges at Solid draws
  otherwise (one pair per setting), up to eight with Gray ink's looks too (#418), and the pieces of the strokes it
  draws.
- tests/test_erase.c holds `k_look`, CRCs of erase-stroke renders recorded from the 1.1 engine
  (`GRIMOIRE_GOLDEN_PRINT=1 build/test/test_erase` prints a fresh table). FORMAT.md freezes how an
  erase stroke draws from 1.1 on: re-record it only for a change meant to alter that look before
  1.1 ships, never after, and never to make another change pass.

## Text and the keyboard

- The Gothic bold is the pixel glyph overprinted one design pixel to the right. Above U+007F,
  `pixel_bold` builds each glyph's bold once (cached with the glyph): the letter takes the
  overprint, and a mark that stands apart from it (wholly above or below its largest part) is
  drawn as designed where the overprint would close a one-pixel gap in it (the dots of ü, a
  tilde, a hat, a caron, a ring, a double acute). Acutes, graves, the dots of ¡ and ¿, and the
  two-pixel-gap marks of î ï ÿ keep the overprint. In ß, ø and Ø (`bold_keeps_gaps`) each
  one-pixel gap moves one design pixel right instead of closing; otherwise ß reads as B and ø/Ø
  as a theta. `pixel_drop` sets Jersey 10's inverted exclamation mark (U+00A1) two design pixels
  lower in every Gothic weight: the font draws it exactly as its i, and two pixels is the depth of
  the face's descenders. ASCII never takes these paths and draws as it always has.
  `font_face_has_glyph(face, cp)` tells whether a face has its own glyph, without the Terminess
  or DotGothic16 fallback; `font_has_glyph(face, cp)` also counts those fallbacks. Where the chain
  ends with no glyph (`pick_face`), a visible character is drawn as a box (`missing_box`, 2.1.0-beta.2):
  a hollow rectangle in a cell of Terminess at the asked size (the room its missing glyph took before),
  0.6 of the line tall, its sides a 24th of the size, the same in every face, weight and theme (never
  overprinted) and measured as drawn, so fitting, "...", centring and the fit checks count it; whitespace
  takes a space's room and what is meant to be unseen (Unicode's controls, format characters, combining
  marks and default-ignorables, `UNSEEN`) none. `font_drawable_copy`, through which `ui_name_label`
  shows names, leaves out only those unseen ones: a name in simplified Chinese shows its boxes, never
  looks cut short.
- Classic's fonts (2.1, Rust only). `FONT_FAMILIES` in font.rs is the face table: each family's
  settings.ini id, its name (never translated), the short name Settings' chip shows, its Regular and
  Bold files, its scale and its share-page file names. Terminess is first and the default, at scale 1;
  `font_set_family` maps Classic's faces to another family (Regular for text, Bold for bold, titles and
  caps; FIXED and FIXED_BOLD stay Terminess, as do the icons), and Gothic's map never changes. A size is
  a line height (ascent to descent), and each family puts a different share of its line into its
  letters, so each is drawn bigger than asked by its scale: Atkinson Hyperlegible Next 1.10 and Noto Sans
  1.065 match Terminess's x-height (0.42 of the line), Literata 1.15 is the largest at which every screen
  still fits in Spanish (1.23 would match; its serif wants the room). Layouts are Terminess's as they
  were: make l10n-check runs every screen in each family (Languages). A glyph a family lacks (Greek,
  Cyrillic, arrows, the Latin Extended-A letters Atkinson lacks) comes from Terminess at the asked size,
  a bold face's from Terminess Bold (`FaceMap.fallback`), then from DotGothic16, so Japanese is drawn
  as in every theme; kerning stays inside a face (the families keep their GPOS pairs, which stb reads).
  The glyph cache keys a glyph by its file, so a change of font loses nothing cached. A glyph's bitmap
  has a greatest size, whoever draws it and at whatever size: 4,096 px each way and 4 MiB in all, what
  the cache holds (font.rs, `GLYPH_SIDE_MAX`, `CACHE_BYTES_MAX`). Its size is worked out before anything
  is made; a larger glyph has no bitmap, keeps its advance in a line and leaves its place empty, and an
  icon of that size is not drawn. A screen's text and icons are far under it. The files are
  static Regular and Bold instances of Google Fonts' variable fonts, cut to Latin, Latin-1, Latin
  Extended-A and General Punctuation (238 KB for the six: `assets/README.md`).
- Settings > Font (library.rs, `Modal::Font`, 2.1; a page of the new Settings menu since #115): in Classic
  Settings' Display category has a Font row, "Font: Terminess" (the family's short name, or the family name
  of one of the owner's own fonts); Gothic has no such row (`Show::ClassicOnly`). The row opens the Font
  sheet, a Settings page with Back at its top left and the X at its top right: a sample card (the
  highlighted font's name at the title size, a translated sentence at the text size, digits and accents at
  the small size, all drawn in it), then a row for each family drawn in itself and a check on the one in
  use. The sheet's own words stay in the font in use (in Terminess while that is one of the owner's own,
  2.1.0-beta.2: Your own fonts, which also adds the headings Built in and Your fonts, the rows of
  grimoire/fonts and their pages). A tap on a font applies it at once (`font_apply_pick`): it saves
  `font=` (and `font=file:` for one of the owner's own, or takes such a line away when a family is
  tapped, also the family that shows while that font does not draw), restyles the share pages and redraws
  with a Full refresh, as a style change does. Back and Esc return to Settings and the X closes all of
  Settings (`close_settings`), each keeping the font tapped, as Language keeps a language picked.
  `font_with_family` draws a family's row and sample and puts the font in use back.
- The keyboard's text is UTF-8 and its keys carry code points (`KB_KEY_*` below 32 for the named
  keys, `KB_KEY_FLICK` + row for the kana pad's own keys). There are four pages of characters,
  letters, symbols, accents and kana (`Keyboard.page`); the first three have `-`, `'` and `.`
  beside the space bar and two page keys, #+= to the symbols page and áé to the accents page, each
  labelled abc on its own page to go back to the letters (Go to page's number pad is a fifth page).
  In Japanese the letters page's accents key is あ instead (`KB_KEY_KANA`: the accents page has
  nothing a Japanese name needs), and the kana page is a phone's flick pad: twelve keys in three
  columns, あ か さ / た な は / ま や ら / わ ゛小 ー, where a tap types the row's first kana and a
  swipe left, up, right or down the rest (`k_kana`: tap, left, up, right, down, 0 where the row has
  none, and a row with nothing that way types its first). や keeps a phone's brackets on its
  sides, ゆ above and よ below; the bottom row's 、 key holds 、。？！・ on its flicks. Its keys
  type on the lift, not on the touch-down, since which kana it is is the swipe: `Keyboard.flick`
  holds the way the pressed key is swiped (0 still on it), the key's label shows that kana while
  the finger moves, and the pen may end well off the key. One modifier key (`KB_KEY_KANA_MOD`, ゛小)
  rewrites the character before the caret (the one typed last) instead of adding one (`change_last`, `kana_cycle`):
  unvoiced, voiced, half-voiced, small, round again (か が か; は ば ぱ は; つ づ っ つ; や ゃ や),
  which covers dakuten, handakuten and the small kana in one key. カ (`KB_KEY_KATA`) switches the
  pad to katakana and back (`Keyboard.kata`; the labels follow), and it types on the lift too.
  Every kana the pad types, both scripts, and 、。？！・ー゛小カ, is drawn in every theme:
  DotGothic16 covers what the pixel and Terminess faces lack. `keyboard_upper()` is the shift case map (Latin-1 and Latin
  Extended-A), `keyboard_key_rect()` locates a key on the page showing (for tests and scripts), and
  `keyboard_open` keeps valid UTF-8 and drops control characters and broken bytes. A key types a whole character; backspace removes one,
  and held it removes one after another (below). In Spanish
  the letters page's middle row ends with ñ after l (`k_row_es`), as Spanish keyboards have it, and
  is then as wide as the row above; the accents page keeps ñ in every language.
- The shift key has three states, a tap each and round again (`Keyboard.shift`, `KbShift`; 2.0.0-beta.2,
  the owner, 2026-11-05: "next toggle shift in typing toggles off shift for next char then shift on which
  makes longer caps strings possible"): off; `Once`, the next letter's capital, then off (a key with no
  capital, a digit, a symbol or the space bar, leaves it waiting for a letter, as shift always did); `Caps`,
  every letter a capital through digits, the space bar, delete and the page keys, until the next tap. Both
  on-states draw the shift key pressed (black, its label white) and the letter keys in capitals (`key_label`);
  caps on adds a white bar under the label, as wide as it (`caps_bar`), so the two read apart with no word to
  translate. A tap from off or from caps on changes every letter key's label, so it refreshes the keyboard
  (as shift always did); the tap from once to caps on refreshes the shift key alone, as does every tap on the
  symbols page, where no label changes case (`shift_shows_on_keys`), and a letter typed with caps on refreshes
  only what any letter does. `keyboard_open` starts every keyboard with shift off, so caps
  on ends when the keyboard closes (Find's Done with no page to go to keeps its keyboard open, and the state
  with it). A paired keyboard's keys neither follow this state nor change it: each types its own character, its
  own Shift giving the capital (`type_char`).
- The caret, the selection and the clipboard (2.1.0-beta.2, issue #36). The text has a caret,
  `Keyboard.caret`, a byte offset at a character's first byte (or the end), and a selection's other end,
  `Keyboard.anchor` (the caret's own with nothing selected); `keyboard_open` puts both after the text, so
  typing a name goes on as it always did. A key types at the caret, in place of a selection
  (`replace_selection`: a character that would not fit is not typed); delete takes the selection, or the
  character before the caret; the kana pad's ゛小 the character before the caret. The text line holds three
  keys at its right end on every page but the count pad's (`line_keys`, each a letter key's width, the
  line's 120 px tall): the edit key (md-content_copy), ◀ and ▶ (the chevrons), so the text box is the line
  left of them (`field_rect`). ◀ and ▶ move the caret a whole character, at the touch-down (as a character
  key types), and with a selection let it go at its start or end; held, they repeat as delete does
  (`keyboard_repeat` repeats whichever of the three is held, `can_repeat`: until the caret can go no
  further, so a hold on ◀ at the start never starts, and delete held inside the text stops at its start).
  A contact on the text itself (`Keyboard.field_drag`) puts the caret at the character boundary nearest to
  it, at the touch-down, from where the line was last drawn (`caret_at_x`: left of the text, its first
  shown character; right of it, the end), and its moves select from there to where it is; the lift leaves
  it. The count pad's line takes none of this: its count has its caret at the end, always. The line shows
  the text from `Keyboard.scroll`, kept so the caret is in view (`text_scroll`: from where it was, or the
  caret if that went before it; on until the text to the caret fits; back while all the rest fits), which
  with the caret at the end is the text's longest tail that fits, what it always showed; only what fits is
  drawn (`shown_end`), so nothing is cut with "...". The caret after the text is drawn as it always was (5
  px, 4 px on); between two characters it is 3 px in the space before the second, never over a letter. A
  selection is white on a black box as tall as the caret, with no caret beside it. The edit key opens the
  edit page (`EDIT_PAGE`, `Keyboard.prev_page`): Select all across the page, Cut, Copy and Paste, Start
  and End (the caret to the text's start and end), in the four rows' height above a bottom row of Cancel,
  the way back (abc, あ from the kana pad, 123 from the number pad), space, delete (as wide as Done, for
  Spanish "borrar") and Done; the edit key is drawn pressed there and goes back too. Its keys act at the
  lift, as the page keys do. Cut and Copy take the selection to the keyboard's own clipboard
  (`keyboard_clipboard`, a thread-local string), never the lasso's (clipboard.rs, ink); it lasts until
  Grimoire closes, across every keyboard, and nothing writes it to a file. Paste types it at the caret in
  place of a selection, as much as fits, cut between characters, control characters left out as
  `keyboard_open` leaves them out; on Go to page's number pad (or its edit page) the digits alone. Copy, and
  Cut or Paste with nothing to do, change nothing and draw nothing. A move of the caret or the selection is
  `KbResult::Moved`, with the text line to refresh: drawn and refreshed as a key's typing is
  (`app_keyboard_pointer_split`, `app_keyboard_press`, `app_keyboard_tick`), but Find's rows are not made
  again for it, the text being as it was. A key inside the line (◀, ▶) refreshes no rect of its own over the
  line's (the line's refresh holds its pressed look), so a tap is still one refresh at the touch-down and one
  of the key at the lift. A paired keyboard's Left, Right, Home and End (Shift held: the selection grows or
  shrinks) and Ctrl or Cmd with A, C, X and V (not with Alt) do the same on any keyboard open but the count
  pad (`keyboard_key_input`; `app_text_key` in app.rs, before any shortcut is looked up; a keyboard is read at
  all only while Settings > Shortcuts is on, as for every key):
  they reach the keyboard as Esc does, through `app_type_text`, whose touch-down on the text box now carries
  the input too, so it is taken as a contact on no key and moves no caret. Since #266 the same way, with
  neither Ctrl, Alt nor Meta held, Esc is Cancel, Backspace delete, Enter Done, and a character key types its
  character (`keyboard_hw_char`: the US layout with Shift, the keypad's digits and signs; `KbInput::Char`) at the
  caret in place of a selection as the key with that character does, never past the 95 bytes the text holds and
  never a control character; Go to page's number pad and the count pad take a digit alone. Each is drawn and
  refreshed as a key's typing is, without a key of its own (the text line alone). The keys that type come
  before the sheet under the keyboard too (`library_modal_key`: the Package Store's, the All apps page's), and
  `library_keyboard_area` answers the Package Store's keyboard. With no keyboard up every key does what it did.
- On the Library, the sheet a keyboard was opened from stays drawn under it, the Wi-Fi page included:
  `LibraryState.kb_parent` names that sheet, and `draw_modal` draws it before `keyboard_draw` puts the keys
  over its lower half. The keys take every contact; the page below is not a tap target while they are up.
  (The editor's pages, Find and the Pages view already keep their page under their keyboards.)
- Every keyboard host (the Library's sheet, the Pages view's Page name and Go to page) hands its pen
  and finger events to `app_keyboard_pointer` and its tick to `app_keyboard_tick` (app.c), so a key
  costs the same over any screen. A sample that changes nothing (the pen resting on a key sends one
  at every digitizer frame) draws nothing; a key that types draws the keyboard once and refreshes
  the text line on the fast waveform, flushed on its own, then the key; 900 ms after the last key
  (`Keyboard.settle_at`) one GL16 of the keyboard cleans up the dithered keys. Nothing under the
  keyboard is drawn until it closes, and a settle the editor had due on the page (a stroke's GL16,
  the panel's) is dropped while the Pages view covers it: the view's opening refreshed the whole
  screen and its closing composes it again. The Pages view used to refresh the text line and the key
  as one fast rectangle from the text down to the key and to draw the whole keyboard at every
  sample: on the Kindle each key's refreshes then overlapped the one before and waited in the
  driver's queue for it (docs/INK-PERFORMANCE.md), and the text fell further behind with every key.
  tests/scenarios/j_pages_keyboard.qs holds both keyboards to the same refreshes and draws.
- Delete held down repeats on every page that has it (letters, accents, symbols, the number pad, the kana pad,
  the count pad), in every keyboard: the owner's "hold del long enough in keyboards to quick delete", "low ish
  delay but not too low", "repeat rate high so it feels snappy", "not too high" (2026-11-05). Its touch-down
  deletes one, as a tap does, and when text is left starts the hold (`Keyboard.repeat_at`, `KB_HOLD_MS` = 400
  ms ahead); then `keyboard_repeat` deletes one when it is due and the next is due `KB_REPEAT_MS` = 65 ms
  later (about 15 a second, the same rate all the way: no speeding up to words). It runs at the samples of the
  contact holding the key (`app_keyboard_pointer_split`, by the sample's time: the pen resting there sends one
  at every digitizer frame) and at the screen's tick (`app_keyboard_tick`, which every keyboard host calls,
  the link card's Rename keyboard too): the main loop goes round at least every 30 ms, its input poll's
  timeout, so a repeat needs no wake of its own, and with no hold the tick tests one field. A repeat draws and
  refreshes as a key's typing does, the text line alone (the key stays pressed), and returns
  `KbResult::Changed`, so a screen that follows the text follows it (`findsheet_tick` makes the Find sheet's
  rows again and the editor refreshes them after the text line, as for a key). It never queues a refresh
  behind another: while the last fast refresh may still be on the panel (`display_fast_busy`: the quiet
  thread's books of the newest DU, or 300 ms since the last refresh without them; never in the simulator) a
  due repeat waits, and then deletes together the repeats that came due meanwhile, `KB_REPEAT_BATCH` = 3 at
  most (one DU at room temperature), in one refresh; the next is due on the same schedule, those past the
  batch skipped. So the text shown is at most that one refresh behind the text, and nothing is deleted after
  the lift. The hold ends at the lift, a move off the key (back on, it does not start again), the text gone
  (a hold on an empty field, or on the count pad's opening 1, which its touch-down clears, never starts),
  the keyboard closing, a new contact (a second finger's key ends the first's, a hardware key's touch on the
  text line too), a hardware keyboard's key on a count pad (`app_keyboard_press`: the digit it types is never
  the next repeat's), and `keyboard_holds_end`, which `app_sleep` and `app_switch` call for every keyboard at
  once, since the lift may never reach one then. A hardware keyboard's Backspace is not repeated: text fields
  take no typed keys (only Esc, their Cancel, and the keys that move the caret, select and copy and paste:
  above), and on the count pads `hidkeys_event` drops the kernel's autorepeat (value 2) as it does for every
  key; so a held arrow moves the caret once.
- The count pad's - and + held repeat the same way (#119): the same `KB_HOLD_MS`, `KB_REPEAT_MS` and
  `KB_REPEAT_BATCH`, the same ends of a hold, its Done drawn with the count as for a tap. A hold stops at the
  pad's limits (`can_repeat`: - at 1, + at its most, the pages the notebook still holds), and one on - at 1 or
  + at its most never starts. tests/scenarios/z_pages_add_9_hold.qs holds them by the script's clock.

## Languages

- English is in the code, and every string a person sees goes through i18n.h: `_()` looks one up
  now, `N_()` marks one in a static table (looked up where it is drawn), `C_(ctx, s)` and
  `NC_(ctx, s)` add a context that tells two meanings apart ("paper", "tool", "month", "date",
  "key"...), and `NG_(one, many, n)` gives the plural form for n. Each language is
  `po/<lang>.po`, compiled by msgfmt to `po/<lang>.mo`, which is committed (building needs no
  gettext) and embedded like the fonts: `build/gen/l10n.c` holds every po/*.mo, named by its file
  (po/es.mo is "es", po/ja.mo is "ja"). The list of languages (code, name in the language itself,
  number of plural forms, plural rule) is `k_langs` in src/i18n.c, English first. Japanese has one
  plural form (`plural_zero`); its kana and kanji come from DotGothic16, the embedded fallback.
- Lookups (i18n.c) read a GNU .mo as msgfmt writes it, in either byte order: a binary search over
  the English strings, a context stored as `ctx\004English`, a plural's forms one after another.
  A string the catalog lacks, or leaves empty, gives the English: the very pointer the code passed.
  A catalog is checked whole when its language is set (`catalog_open`: the tables and every string
  inside the file, the English in order, or a search could miss), and one that does not read is
  refused whole: its language is English, logged as `i18n: the catalog for es is damaged; using
  English`.
- The compiler checks every printf against the English: the lookups are declared `format_arg`.
  Clang heeds one per function, so `NG_` is a `?:` of two lookups, one checked against each English
  form (`i18n_ng`, never 0 and extern, keeps the `?:` from being folded away). msgfmt --check (make
  l10n, make l10n-check) and tests/test_i18n.c check each translation against its English: the
  same arguments, of the same types, positions allowed (all numbered or none).
- Plural rules are written by hand in i18n.c (`k_langs`); a catalog's Plural-Forms line is only
  data. tests/test_i18n.c holds that line to `k_rules`, the test's own copy of each rule, kept in
  step with i18n.c by hand; the function in i18n.c is checked only by the `plurals` test's counts
  (Spanish at 0, 1 and 2), so a new language adds such checks of its own.
- Which language: settings.ini `language=`, `auto` by default (a code this version does not speak
  works as `auto` and goes back into the file as it was). For `auto`, `i18n_detect` at startup takes
  the first that is set of `GRIMOIRE_LANG`, on the Kindle the `LANG=` line of
  `/var/local/system/locale` (its `LC_ALL=` line without one), then `LC_ALL`, `LC_MESSAGES` and
  `LANG`; a language Grimoire does not speak is English. main.c sets the language before anything
  is drawn or said (`settings_language` reads the one line), and Settings > Language applies a
  pick at once (`i18n_apply`). docs/KINDLE.md has the log lines.
- What stays English: identifiers. `paper_name`, `tool_name` and `music_part_name` are names for
  the API and the log; the screens show `paper_label`, `tool_label` and `part_label`. English too:
  settings keys, tool keys, file and folder names, log lines, the studio's preset keys and the
  magick command, and everything drawn on a page: paper is the same in every language, Cornell
  headings included, so pages, PDFs, PNGs, thumbnails and grimoire-export's renders never depend
  on it (tests/test_i18n.c, `paper_is_the_same_in_every_language`). Names people give stay as
  typed.
- How strings are written: whole sentences, with %s for values (APP_NAME, the Kindle's folders,
  the pull command), never pieces glued together. A choice is one sentence per value (the pen
  button's rows, the sleep screen's rows). Dates go through `format_time_short` and
  `format_date_short` (util.c), whose formats are translated too (`C_("date", ...)`, reordered by
  position; the months are `C_("month", ...)`). TRANSLATORS comments say what a string is and how
  much room it has, as px at a size ("284 px at 34 px"). xgettext attaches a comment only to the
  first marked string after it, so a group's comment (tools, papers, music parts, Pen feel's
  sliders, months) sits on the group's first entry.
- Text that fits, since a translation can be longer than the English. `font_draw_wrapped` and
  `font_wrap_lines`: up to N lines broken at spaces (a word wider than the line is broken between
  its characters); two lines are balanced, unless a break right after punctuation makes the longer
  line at most half again as long ("Fino, sin margen" breaks after its comma). `font_fit_px`: the
  largest size that fits, among the sizes the face really has (Jersey 10 has whole steps only, 44
  px to 34 px being the one that counts). `ui_text`: one line, else smaller, else lines. Toasts
  take two lines where one would be cut (`ui_toast_rect`). `ui_chip_w`: a chip grows with its text
  and keeps it 43 px from Gothic's pointed ends (for a chip 100 px high). `ui_button_need_w`: a row of
  buttons widens to its widest need (the Library's top bar, up to 220 px; hosted, Back to KOReader
  takes only its own room). `ui_button_text_px` and `ui_button_text_at`: a grid of buttons draws
  every label at the smallest size any of them needs (Custom music's parts). In Gothic a label
  keeps 4 px inside a button's carved inner line (10 px in, 13 for a primary button, 2 px wide): a
  170 px button holds 138 px of label (132 primary), in Classic 154. `i18n_copy` copies translated
  text into a fixed buffer, cutting only between characters (toasts and calibration's notes).
- The fit check: `font_set_overflow_hook` hears of every text cut short (`font_draw_centered`,
  `font_draw_left`, `font_draw_wrapped`) and of a word broken between letters. Names are not
  reported: `font_draw_left_name` (a notebook's, a folder's, Settings' data path) shortens with
  "..." by design. With `GRIMOIRE_CHECK_FIT=1` the simulator and the headless runner list each cut
  (`fit[es]: "..." needs W px, has R`, once per text and room) and exit 3, and make l10n-check
  runs every screen so, in every language and style, and in English and Spanish in Classic with each
  font of Settings > Font (2.1; docs/SIM.md). Text no scenario reaches (rare notices, the Share screen
  without an address, Pen feel's raw labels) is measured in tests/test_i18n.c, in each font too.
- The share pages: httpd.c writes `<html lang=..>` and escapes every translation as text, as it
  does names (a catalog is third-party input, and none may add markup; share_check serves the pages
  from a catalog full of markup). /api/list.json keeps the English identifiers. The studio's words
  are web/studio.js's: `t()` for words shown, never for keys, file names or the magick command;
  `N_` marks the preset names, which are keys too; `tPages` gives the page-count plural. `make
  l10n` extracts them under the context "studio", and httpd.c sends that context to the page as
  `window.GRIMOIRE_L10N` (English to translation, through `json_str`), each plural in its form for
  the notebook's page count (`i18n_getnc`). Gothic's bold on the web is a text-shadow, which fills
  in accents, so letters past ASCII go in spans of class `na` without it (`html_esc_bold` in
  httpd.c, `setText` in studio.js).
- Improving a language or adding one: docs/TRANSLATING.md.

## On-disk layout (root = /mnt/us/grimoire on Kindle, $GRIMOIRE_ROOT or ./grimoire-data in sim)

Lock files (`import/.lock`, `graph.ini.lock`, `graph-all.ini.lock`, `.cache/pdf/<id>.lock`) sit beside what
they guard. A root on a file system without advisory locks cannot hold them: `GRIMOIRE_LOCKS` then names a
folder that can, and each lock is `<that folder>/<hash of its natural path>.lock` (`util::lock_file_path`).
Unset on the Kindle.

```
root/settings.ini              current tool, panel, every tool's params, calibration and the
                               panel it was made on, sleep, style, language, port... (unknown
                               keys kept)
root/settings.ini.unread       a settings.ini that was there but could not be read, kept aside;
                               never read
root/folders.ini               the folder names, one per line
root/sleep.pgm                 the pinned sleep screen (P5)
root/notebooks/<id>/notebook.ini   name, folder, paper, created, modified, last_page,
                                   next_page_id, pages=<id,id,...>, page_w, page_h (unknown
                                   lines kept)
root/notebooks/<id>/p<pageid>.qpg  binary page (see docs/FORMAT.md)
root/notebooks/<id>/p<pageid>.qpg.damaged-<time>   a page that could not be read, kept
root/notebooks/<id>/thumb.pgm      binary PGM thumbnail of page 1 (P5)
root/trash/<id>/               deleted notebooks are moved here, never unlinked
root/fonts/, fonts/.cache/     the owner's own fonts, and the check's previews and marks (Your own fonts)
/var/local/grimoire/<16 hex digits>/fonts/   the check's verdicts for a data root, outside it (the Kindle; Your own fonts)
root/.font-inuse               the crash guard of a font of the owner's own (Your own fonts)
root/PDFs/<folder>/<name>.pdf  the PDF mirror (an export, not data)
root/.cache/pdf/<id>/          the notebook PDF's page streams (disposable; docs/FORMAT.md)
root/.passcode-paused          legacy beta.1 recovery marker (new sessions never create it)
root/.passcode-left-off        how many starts were told a restart left the passcode off
root/.koplugin-installed       the build whose KOReader plugin went into koreader/plugins, or
                               "removed" (Kindle integration); a Library start that finds no
                               KOReader deletes it
```
All writes are atomic: write `<file>.tmp`, fsync, rename. Page saves happen about 2 s after the
last pen-up, at every press of the power button, on page change, on leaving the editor and on
exit. `store_add_page` never writes over an existing `p<id>.qpg`: it takes the next free id.

Reads of the data folder take plain files only. What is read there through `util::read_file`,
`util::read_file_max` or `util::open_read_nofollow` (the store's files, the pictures, the template and import
scans, the marks, the share zip's raw copies, the clipboard, the compaction lists, the shortcut files, the PDF
cache's records, an import's `links.part`, `names.part` and `webs.part`, a notebook's `nav.ini`, `links.ini` and
`doclinks.ini`) is read only when the entry at the name itself is a plain file (a link, a folder or anything
else there reads as a file that is not there, or, for the shortcut files and a notebook's `nav.ini`,
`links.ini` and `doclinks.ini`, as one that is there and does not read: nothing of it is used, and an edit
that would write a sidecar that does not read (a page's name, a link) is refused, so it is never written
over), and the open never waits. Folders on the way to a file may be links (the data root, `notebooks/`, a
platform's folders, a test's folder): only the last name is held to this. The small text files are read up to
a limit (`util::read_file_max`: settings.ini, notebook.ini, folders.ini, bg/pages.ini and bg/index.ini 1 MiB;
an import folder's mark 4 KiB; import/.attempts 64 KiB; an import's links.part 4,194,314 bytes, names.part
406,000 and webs.part 4,194,304, the most one worker's walk can have the first slice write; a PGM 64,000,064 bytes, its largest
picture and a header; and, by the same bound in its own reader, a compaction list 64 KiB). A read that fails
midway leaves any of them unread rather than cut short, so a settings.ini or notebook.ini cut short by a read
error is never parsed as a shorter file and saved back so. Page files and pictures have no size limit of their
own, and a read that fails partway leaves them unread too: a page file that is there but does not read is not
opened (the editor says so) and is left as it is. A settings.ini that is there but was not read is moved to
`settings.ini.unread` before the next save. An entry at a page's name that is no plain file is set
aside as a damaged page is. The system's own files (/proc, /sys, the Kindle's locale file) are read with
`util::read_system_file`, which follows links. The scans of `import/`, `templates/` and `photos/` take only
real folders and plain files. Temporary files named after the process (`<name>.<pid>`, the mirror's
`<name>.pdf.<pid>.tmp`, the PDF cache's `p<id>.z.<pid>.tmp`, the share spool) are made afresh
(`util::create_fresh_nofollow`): what stands at the name is removed, never opened. `mkdir_p` takes an existing
entry as the folder, a link to one included; code that prunes or empties a folder of Grimoire's checks that
folder first (`util::no_link_below`, `pdfcache::real_dirs`, the previews' sweep). The mirror's sweep of stale
temporaries works in the mirror folder the user chose. Your own fonts' files are read the same way: the crash
guard (`grimoire/.font-inuse`, at most 1 KiB) and the check's `.slow` marks and previews by
`util::read_file_max`, and its verdicts from a descriptor of the folder that keeps them (`userfonts::read_at`,
never through a link and never waiting).

The page size: a new notebook gets the device's (`store_set_device`), and
`store_notebook_page_size` is what every reader and writer of its pages asks. A notebook.ini
without a size (or with one outside 100..6000) takes the size most of its page files have, by
their first 16 bytes, a tie going to the first in page order (`notebook_size_from_pages`, which
stops reading once one size has more than half the pages); with no readable page, the device's.
The next save writes it, and the Library's listing writes it once for a notebook whose size it had
to find. The editor reads pages with `store_load_page` at that size and exports with
`store_read_page`: a page file of another size has its points scaled to it (`scale_page`, logged
once per run), a missing page is blank paper of it, and one that is there but does not read is not opened (the
file stays as it is). The Custom music sheet counts systems for
the page it is for (`musicbuild_open_page` carries that page's size, and `music_max_systems` takes
its height). Calibrations follow the panel the same way: at startup `app_init` passes each through
`calib_to_panel` (calib_fit.c). It takes the record (`pen.panel`, `touch.panel`; none
means an 1860x2480 Scribe's) by pointer, decides by the calibration's own scale which panel it was
made on (the first it spans of the recorded one, this one, 1860x2480 and 1986x2648; spanning none,
the recorded one), scales it to this panel if that was another, sets the record to the panel it
took, and says what it did (`CALIB_SAME`, `CALIB_SCALED`, `CALIB_MADE_HERE`). app.c logs that and
records this panel, written at the next settings save. docs/FORMAT.md has the rules,
docs/KINDLE.md the log lines.

## Forward compatibility

The rule is "carry what you do not understand" (docs/FORMAT.md has every byte and rule). Going
back to an older Grimoire is a one-file copy, and 1.0.0-beta and rc.1 can never be fixed.

- In memory: `Page.readonly` (a page this build cannot fully read: shown as far as it can be,
  never changed or written; the editor refuses writing, erasing, clearing, paper changes and
  undo/redo on it with a toast), `Page.tail` (the chunks after the strokes, written back
  verbatim), `Stroke.ext` (the record's three spare bytes) and unknown paper kinds (kept in
  `Page.paper`, drawn blank as "Newer paper"). store.c keeps unknown settings.ini and notebook.ini
  lines, and a known setting's value it cannot use, as they were read.
- `store_recover_pages` (from `editor_open_notebook`) brings back a `p<id>.qpg.damaged-<time>`
  copy that opens now, for a page still in the page list whose `p<id>.qpg` is missing (both are
  kept when it is there); real damage stays aside.
- New page data goes in the ext bytes, the erase-stroke seed bits, paper values or chunks;
  notebook-wide data goes in files of its own; notebook.ini and settings.ini hold only what
  1.0.0-beta may forget. Never bump the page version or add a tool id while 1.0.0-beta is in use.
  1.1's keys are of that kind: without `page_w`/`page_h` a notebook takes the size most of its
  pages have, without `pen.panel`/`touch.panel` a calibration counts as an 1860x2480 Scribe's
  (and its own scale has the last word), and without `language` the language is automatic.
- The stroke parameter ranges (`k_params`) are frozen in both directions while 1.0.0-beta or
  1.1 is in use: a wider value travels in the ext bytes or a critical chunk. A safe
  (lowercase) chunk must never depend on page coordinates or the page size.

## Kindle integration

- Scriptlet `documents/Grimoire.sh` (hdnext jailbreaks; KUAL is obsolete there) carries the app:
  it unpacks it into `/mnt/us/grimoire/app` when its BUILD_ID differs, then detaches
  `app/grimoire.sh`, which: sets `preventScreenSaver 1` while Grimoire starts (Grimoire turns it
  off again unless Sleep after is never), hides pillow (status bar), SIGSTOPs the framework
  processes so nothing else draws or eats input, preserves the Device Passcode (below), runs the
  binary, and on exit restores everything (SIGCONT, pillow, screensaver) and starts the
  home booklet. On a locked Kindle (power service state `screenSaver`, `readyToSuspend` or
  `suspended`) the restore does not write the screen saved at the start back: it would cover the
  screensaver or the passcode prompt. A start from the Library maintains an explicitly installed Grimoire plugin
  (`root/.koplugin-installed`). Fresh installations leave KOReader untouched; Settings > KOReader
  opts in. Deleted plugins stay deleted. A KOReader reinstall needs consent again.
- Both launchers refuse a plain start inside KOReader (exit 3): `KOREADER_DIR` set, or `pidof
  reader.lua` succeeding. KOReader holds the pen and the touch screen, and Grimoire's exit would
  wake the Kindle UI underneath it. KOReader's way in is its Grimoire plugin
  (kindle/koreader/grimoire.koplugin), which hands over in KOReader's own exit path. It wraps
  `Device.exit` for one exit and asks for KOReader's restart. KOReader's `Device:exit()` is the
  only place it lets go of the pen, the touch screen and the screen; after it, the wrapper runs
  `app/grimoire.sh --hosted koreader` in the foreground, and reader.lua's exit code 85 then makes
  `koreader.sh` start KOReader again in the same session, whose own start reopens the book.
  koreader.sh keeps the Kindle UI paused across the restart, so nothing cycles the framework: no
  home screen shows in between, and the passcode stays paused. It fails safe: the wrapper runs in a
  pcall, so a failure still ends in code 85, and a launch marker that outlives the hand-over tells
  the user at KOReader's next start. Hosted mode refuses unless reader.lua, started by koreader.sh,
  is among the launcher's parents, with koreader.sh among its ancestors, and has let go of
  `/dev/input`. If KOReader left the native UI running, Grimoire owns its pause/restore. It keeps the launcher's lock, priority, firewall hole, watchdog and log, and leaves the screen
  dump, pillow, the home booklet, volumd, lab126_gui and the passcode to KOReader. In the app,
  `GRIMOIRE_HOST=koreader` makes Exit read Back to KOReader and sleep mode 2 show the page.
  `Grimoire.sh --unpack-only` and the `# Capabilities:` lines (`hosted` among them) are for the
  plugin; docs/KINDLE.md has the flags, the exit statuses, the hand-over step by step, the
  plugin's install and how a tool reads the Capabilities lines.
- The native Device Passcode remains enabled on a Library start. On sleep the app yields
  pen/touch grabs and resumes the native UI; only `outOfScreenSaver` takes it back. Input received
  while yielded is discarded before coordinate logging. Reacquisition drains stale events and
  resets contacts, and the UI commands have an ordered three-second bound. Native PIN forces
  the stock sleep/lock screen and prevents stop-framework mode. Old beta.1 recovery markers are
  still consumed without guessing a missing PIN flag. A KOReader session normally already disabled
  PIN; Grimoire inherits its host's policy. See KINDLE.md for the boundaries and device test status.
- The binary EVIOCGRABs the pen and touch devices. The power button (not grabbed) is watched: a
  press saves, the power service sleeps and wakes the Kindle inside Grimoire (next section), and a
  4 s hold saves and exits. Signals SIGTERM/SIGINT/SIGHUP save and exit cleanly. Whichever way
  Grimoire ends, the launcher's EXIT trap restores the Kindle UI.

## Sleep and the power button

The power service (`com.lab126.powerd`) sleeps and wakes the Kindle, and Grimoire follows it. A
shell loop of one-shot `lipc-wait-event -s 0 com.lab126.powerd goingToScreenSaver,outOfScreenSaver`
(behind a TERM trap, so it dies with Grimoire and takes lipc-wait-event along) reports its
announcements: goingToScreenSaver draws the sleep screen, outOfScreenSaver is the wake.

- A press (IN_POWER) saves and cancels any fallback the press before it left armed. Its release
  (IN_POWER_UP, value = ms held, -1 if the release was missed) decides in `power_up_action` which
  fallback, if any, the press still needs: a short press while awake waits 2.5 s for
  goingToScreenSaver; a short press on the sleep screen waits 3 s for outOfScreenSaver. A sleep or
  wake announcement that arrives while the key is down answers the press, so its release arms
  nothing; the same goes for a release on a different screen (asleep or awake) than its press.
- Both fallbacks first read `lipc-get-prop -s com.lab126.powerd state` (1.5 s limit). In
  `screenSaver`, `readyToSuspend` or `suspended`, Grimoire sleeps without sending powerButton, or
  stays asleep: the Kindle is locked or asleep, and Grimoire never draws over it. The second wake
  fallback in a row that finds it so saves and leaves Grimoire (`power_wake_fallback`); any wake
  resets the count. In `active` or unknown it requests sleep, or wakes.
- A held press (IN_POWER_HELD at INPUT_POWER_HOLD_MS = 4000, confirmed with EVIOCGKEY) saves and
  exits from any state, and so does a release held 4 s or more whose hold never reached Grimoire.
  The power key is timed by the kernel's event stamps (EVIOCSCLOCKID CLOCK_MONOTONIC).
- `app_leave` (the hold, the second locked wake fallback) never drops a page unannounced:
  `editor_save_now` returns whether the save worked. When it failed, awake, the first try stays
  once (`App.leave_unsaved_at`) with a toast, and another within 60 s leaves without the page;
  asleep it leaves at once. The autosave of a page that cannot be written tries again 2 s later,
  not at every tick.
- The sleep request sends `preventScreenSaver 0` and `powerButton 1` from one ordered shell, and
  the sleep policy is applied again at every wake, so "Sleep after: never" gets preventScreenSaver
  1 back.
- While asleep, pen and touch, side-button presses and pinch begin/move are dropped
  (`power_asleep_drops`), but button releases and pinch ends pass, so one that began before the
  sleep finishes (a button left down would clear the page by its hold right after the wake).
- Asleep on the Share screen, `share_sleep` stops watching the server's listening socket: no
  screen ticks while asleep, so a connection waiting there would make `input_poll` return at once
  and the main loop spin until the wake. It waits in the backlog instead, and `share_enter` (the
  wake's relayout) watches the socket again. With no page to show (sleep mode 0, or mode 1 with
  no pinned page), the sleep screen is `share_draw_asleep`'s card, without the code and the
  address.
- Hosted by KOReader, sleep mode 2 (the Kindle's own screensaver) needs the Kindle UI, which
  KOReader keeps paused and the launcher never wakes, so `sleep_mode` in app.c turns it into mode
  0, the page (logged once). The sleep screen shows any page fitted to the screen, whatever its
  notebook's page size.
- The pure logic and its tests: src/power.c (tests/test_power.c) and src/fbcheck.c
  (tests/test_fbcheck.c).

## Build

- `make sim` (macOS/Linux, SDL3) -> build/host/grimoire-sim
- `make headless` (no SDL) -> build/host/grimoire-headless; `make scenarios` runs every
  tests/scenarios/*.qs. Scenarios check the app's state with `expect` lines (docs/SIM.md): a
  failed check, an unknown script line or a leftover `*.tmp` fails the build once every scenario
  has run, and a headless run waits for the PDF exports it started. A `# root: NAME` line starts a
  scenario from another scenario's data (d_persist, x_turn_calibrated and y_pagesize_1_ksc use
  b_library's, s_passcode_once r_passcode's, y_pagesize_2_back y_pagesize_1_ksc's,
  y_rulings_2_other_size y_rulings_1_sideways's, z_language_kept y_language's), `# env: K=V` lines
  set its environment (`GRIMOIRE_PASSCODE` in r_passcode,
  s_passcode_once, t_passcode_left_off and z_annotate_f_passcode, `GRIMOIRE_BG_DELAY_MS` in
  v_leave_from_editor, `GRIMOIRE_HOST` in y_koreader_hosted and y_koreader_not_hosted,
  `GRIMOIRE_LANG` in y_language and z_language_kept, `GRIMOIRE_SIM_SIZE` in y_pagesize_1_ksc and
  y_rulings_2_other_size,
  `GRIMOIRE_CHECK_FIT` and `GRIMOIRE_SIM_ADDRS` in y_all_screens), `# settings: key=value` lines
  go into its settings.ini, and a `# pdfs: N` line wants exactly N PDFs in its root's PDFs/ folder.
  The rule unsets the test hooks first, so nothing else of the caller's reaches them, and runs
  every scenario in English (`GRIMOIRE_LANG=en`, which ranks first) unless its `# env:` line names
  another language. Every scenario's share server gets a port of its own: GRIMOIRE_TEST_PORT (else 8765) plus its job's slot.
  tests/selftest/pass.qs and fail.qs check the runner itself.
- `make l10n` (for the maintainer, with GNU gettext): xgettext collects every marked string of
  src/*.c, with the TRANSLATORS comment above it, and web/studio.js's (`t`, `tPages`, `N_`) under
  the context "studio", into po/grimoire.pot; msgmerge brings each po/<lang>.po up to date with it,
  and `msgfmt --check --no-hash --endianness=little` compiles each to po/<lang>.mo (the same .po
  makes the same .mo on any machine). `make l10n-check`, part of `make check`: each committed .mo
  must be what msgfmt makes of its .po now (skipped, and said so, without msgfmt), then
  tests/scenarios/y_all_screens.qs runs in every language (English and each po/*.mo) and both
  styles with the fit check, then tests/l10n/long_root.qs (Settings from a data root longer than
  the sheet is wide) in each language, then tests/l10n/hosted.qs (the top bar as KOReader opens
  it) and tests/l10n/templates.qs (the Templates sheet with templates in it, its `# copy:` line
  honoured) in each language and style; the styles include Classic in each other font of Settings >
  Font (`classic-atkinson`, `classic-noto-sans`, `classic-literata`) in English and Spanish, and
  tests/l10n/fonts.qs shows the Font sheet in every language and every font. docs/TRANSLATING.md and
  docs/SIM.md have the rest.
- Dependencies: HDRS holds the Makefile, VERSION and third_party/qrcodegen/qrcodegen.h besides
  src/*.h, so a change of flags rebuilds every program (FBInk's objects follow only their own
  .c files); the test binaries also depend on tests/*.h (beta_format.h among them), and the zip on
  the Makefile. TEST_FLAGS pin `-ffp-contract=on`, because tests/test_golden.c's table holds only
  with contraction on (clang's default, under which it was recorded).
- `make check` -> everything verifiable without the device: the unit tests, the scenarios, the
  share server (tests/share_check.sh), the host exporter, the ARM build, the zip: package-check
  (tests/package_check.sh, what the zip holds, and tests/koplugin_check.sh on the plugin the app
  carries) and launcher-check (tests/launcher_check.sh: both launchers run against stand-ins for
  the Kindle's tools in tests/shims, under each POSIX shell it finds), and l10n-check.
- `make test` (host, ASan+UBSan) -> runs tests/test_*.c. The test builds, the simulator and the
  headless runner stop at the first undefined behaviour (`-fno-sanitize-recover=undefined`).
- `make kindle` (zig cc -target arm-linux-musleabihf, static) -> build/kindle/grimoire
- `make package` -> build/dist/Grimoire.zip. The licenses in its app/licenses: the GPL; the font
  licenses, which follow FONTS and FONTS_CLASSIC in the Makefile (each embedded font needs an
  assets/<family>-OFL-1.1.txt whose family begins the font's file name); every
  third_party/<dir>/LICENSE* or COPYING* as <dir>-LICENSE.txt and CREDITS* as <dir>-CREDITS.txt;
  the stb headers' license, extracted once into stb-LICENSE.txt; musl's COPYRIGHT, from `zig env`'s
  lib_dir; zig's LICENSE, found beside that lib_dir, as zig-compiler-rt-LICENSE.txt (zig cc links
  its compiler-rt into the binary: 64-bit division, float conversions, memcpy and more); and for
  the two parts of FBInk's tree with notices of their own (FBINK_SRC), cutef8-LICENSE.txt and
  dfa-LICENSE.txt, each the head of its source (cutef8/utf8.c, cutef8/dfa.c) and its entry in
  FBInk's CREDITS, the only text the tree has for them. The recipe fails when it cannot find zig's
  LICENSE or musl's COPYRIGHT, or one of those notices. A vendored directory with no license file,
  a font without its OFL text, or a missing notice fails package-check, and so does a change to
  FBINK_SRC until its notice is added. package-check also holds the size guard (the owner's
  decision D23, raised for 2.1.0-beta.2, for 2.2, on main after 2.2 for the Kindle binary, and for 2.4): the Kindle
  binary under 16 MB (16,000,000 bytes) and the zip under 8 MB (8,000,000 bytes).

## Tests

- tests/test_golden.c holds renders recorded from 1.0.0-beta: every paper it knows, a stroke of
  every tool, and a page's bytes. A page someone already wrote must look exactly the same in every
  later version, so it is never re-recorded to make a change pass. It compares on the recording
  host only (clang on arm64 macOS). 2.3.0 changes the papers on purpose, the owner's ask (issue
  #314): of the papers the table knows, the ruled, Cornell, graph and dot papers draw darker lines,
  rust/tests/test_golden.rs lists those renders apart (K_DARKER_PAPERS), and every render of the
  ink alone still matches the table. The papers that came after 1.0.0-beta (Cross grid, Isometric,
  Hexagon and Seyes rule) are recorded from 2.3.0 in a table of their own (K_LATER_PAPERS), Seyes's
  render unchanged since 2.2.0. The renderer's whole fingerprint, which every kept drawing, Pages
  preview and Library card is stamped with, is recorded too (K_RENDER_FINGERPRINT): from 2.3.0, and again
  in 2.4, whose sample page of ink has a stroke of every tip variant (issue #375; 2.3.0's value is in the
  comment beside it).
- tests/test_format.c checks pages against tests/beta_format.h, a frozen copy of the 1.0.0-beta
  page reader and writer (the "Moving between versions" table in docs/FORMAT.md).
- tests/test_font.c pins text renders by CRC, recorded at 56d931c: all printable ASCII in every
  face, both themes and 13 sizes, plus the never-overprinted faces with accents (its accents
  string leaves out ¡, which Jersey 10 now sets lower, and includes the Catalan middle dot). After
  a deliberate rendering change, `GRIMOIRE_FONT_CRC=print build/test/test_font` prints a fresh
  table. Terminess (anti-aliased) entries are compared only with clang on arm64, where they were
  recorded. bold_letters_keep_their_gaps and inverted_exclamation_is_not_an_i guard the Gothic
  bold. The Classic fonts of 2.1 have a table of their own (rust/tests/test_font.rs, K_CRC_FAMILIES:
  each family's Regular and Bold, the same strings and sizes, recorded when they came in); the first
  table is Terminess's and never changes with them. families_unchanged also holds that Title and Caps
  are a family's Bold, FIXED stays Terminess and Gothic ignores the family; families_fall_back_to_terminess
  that a letter a family lacks is Terminess's own pixels. font.rs's the_face_table holds the table
  itself (ids, files, scales, kerning).
- rust/tests/test_terminess_keep.rs holds the Terminess diet: the embedded fonts' cmaps are exactly
  `assets/terminess-keep.txt` (none of the Nerd Fonts glyphs it leaves out is back), and every icon
  the sources draw (rust/src, kindle/, web/, po/ and What's new, scanned for characters, escapes
  (UTF-16 pairs too), hex numbers and the decimals handed to a call that makes a character, in the
  private use areas) is on the list, in both weights, and draws ink. A new icon fails it until the
  list has it and `make fonts-subset` made the fonts again (`assets/README.md`). KOReader's battery
  symbols (U+E778 to U+E783, U+EDA3) are the exception: the Terminess menu patch names them to pass
  over a font that has them, and koreaders_battery_symbols_are_named_and_never_in_terminess holds
  that only the patch names them and neither embedded font has one.
  rust/tests/test_scenarios.rs's a_start_brings_koreaders_terminess_up_to_date holds the start's
  call to `koreader_fonts_refresh`, test_koreader.rs's fonts_follow_the_binary its cases, and
  test_httpd.rs's fonts_icons_and_the_cache `/font/licenses.txt` and the fonts' `Link` header.
  a_start_brings_an_earlier_terminess_patch_up_to_date holds the start's call to
  `koreader_patch_refresh` (rc.6's patch in KOReader becomes the current one, logged once), and
  earlier_terminess_patch_follows_the_binary its cases against kindle/koreader/legacy's real files.
  tests/kopatch_check.lua holds the patch's own choice: Grimoire's copy first, then a font with no
  glyph at KOReader's battery code points.
- tests/test_keyboard.c drives the keyboard API: one_character_keys_at_title_size compares each
  key with font_draw_centered at the title or text size, and typed_name_is_stored_whole sends the
  keyboard's text through store_rename, store_set_folder, export_mirror_path and
  export_mirror_pdf; spanish_letters_have_enye holds the Spanish letters page.
- tests/test_power.c and tests/test_fbcheck.c test src/power.c and src/fbcheck.c, tests/test_qr.c
  the QR drawing, and tests/test_probe.c that the probes' tool names match settings.ini.
- tests/test_i18n.c: lookups, contexts and plurals in the embedded catalogs; every translation
  against its English (the same printf arguments by type, the language's number of plural forms,
  only glyphs that Jersey 10, Jacquard 24 and Terminess regular and bold all have, and that each Classic
  font's Regular and Bold has of its own, Japanese's letters aside) and the
  catalog's Plural-Forms against `k_rules`; damaged catalogs refused whole; the choice of language
  (settings.ini, then `GRIMOIRE_LANG`, the Kindle's locale file, `LC_ALL`, `LC_MESSAGES` and
  `LANG`); dates; paper that never changes with the language; the layout helpers (the overflow
  hook, wrapping, fit sizes, button labels inside Gothic's carved line, button grids, chips,
  two-line toasts); and the widths of text the every-screen scenario cannot reach (rare notices in
  both styles, the Share screen without an address, Pen feel's raw labels).
- tests/test_pagesize.c: notebooks keep their page size, pages an older version scaled come back
  to it, the size found from the page files (the size most have) and recorded by a listing,
  calibration scaling and the panel records in settings.ini, music layouts at both page heights,
  and which fast refreshes are live ink. tests/test_erase.c is the erase-stroke engine's (Erase
  strokes above).
- tests/koplugin_check.sh (run by package_check on the plugin the app carries): every Lua file
  parses (luajit, else luac), and with luajit tests/koplugin_test.lua plays the plugin against
  stand-ins for the KOReader modules it uses, down to reader.lua's `Device:exit()` and KOReader's
  next start; luacheck has its say when installed.
- The launchers' test hooks: `GRIMOIRE_US`, `GRIMOIRE_TMP`, `GRIMOIRE_SYSROOT` and
  `GRIMOIRE_WD_TICK`/`FIRST`/`STALE` exist only for tests/launcher_check.sh and are never set on
  the Kindle. package_check pins every `GRIMOIRE_*` default in the three shipped scripts (the exact
  lines, and no other read of a `GRIMOIRE_*` variable), and that the watchdog watches
  `/tmp/grimoire.alive`, where the binary beats. launcher_check runs one case per shell with no
  `GRIMOIRE_WD_*` set, so the device's 2, 25 and 15 s are used there; its watchdog fakes keep
  running after TERM, the way a stuck Grimoire does, so the check proves TERM and then KILL
  (status 137). The shells run side by side; the check takes about 20 s.
- package_check also wants each third_party CREDITS file in licenses/ (FBInk-CREDITS.txt), and
  builds both power-service watcher command lines from WATCH_EVENTS in src/input_evdev.c: the
  binary must contain them, and `restore()`'s `pkill -f` pattern must match both. launcher_check
  covers the passcode: it comes back only after the home booklet starts (the `lipc-set-prop`
  stand-in notes whether it is set at each appmgrd call), the left-off notice comes at three starts
  and not a fourth, and a marker that cannot be written leaves the passcode on while Grimoire
  still runs. It runs hosted starts under tests/shims/fake-koreader (a reader.lua whose parent is
  koreader.sh, in a scratch `/proc`) and each of their refusals, another Grimoire's lock (exit 1,
  awesome stopped again first), `Grimoire.sh --hosted` inside and outside KOReader, and the plugin's
  install, update, removal by the user and KOReader's reinstall.
- tests/share_check.sh also serves the pages in Spanish, and from a catalog of markup
  (tests/l10n_markup.py puts tags, quotes and an entity before every translation of po/es.mo,
  read through `GRIMOIRE_L10N_DIR`): the index, a notebook's page and the studio must show it as
  text. tests/studio_copy_check.js (with node) tries the studio's Copy command where the browser
  copies and where it will not.

## Getting notebooks onto a computer (three roads, all share export.c)

1. **Wi-Fi, zero setup** - Library > Share starts `httpd.c` on port 8765 and shows the URL
   (`http://<kindle-ip>:8765`) in big type, under a QR code of it. Any browser: index of folders
   and notebooks with thumbnails; per page PNG, per notebook PDF / zip, per folder zip,
   everything zip. `/api/list.json` makes it scriptable. The server only runs while the Share
   screen is open; turning the Kindle and the redraw after waking keep it (`share_leave` returns
   early while `App.relayout` is set), with its downloads and queue. Its page also sends one PDF to the Kindle,
   kept only once the Kindle has asked and the user said Import (Send a PDF from the Share page, below).
   Up to 16 connections at once, each with its own request buffer (a shared one once answered a
   new connection from the previous request); renders fork, two at a time, the rest queue
   oldest first and are dropped when their browser hangs up. The pages use the fonts of the
   Kindle's style (served from the binary, cached a year) and the language in use (Languages
   above): in Classic the font in use (Settings > Font; its Regular and Bold
   as 'Grimoire Text', the browser's serif, sans-serif or monospace after it, and Terminess as 'Grimoire
   Mono' for the studio's command line). The server takes the style and the font as it starts, and again
   when either changes while it runs (Live view keeps it up across screens: the style row, the theme
   shortcut and a tap on a font in the Font sheet call `httpd_restyle`), so the next page a browser loads is in them;
   a page already open keeps its own until it loads again. The fonts' licenses go with them (Rust only): `/font/licenses.txt`
   holds the texts (Terminess's OFL, its Material Design icons' notice and the Apache License, the Gothic
   fonts' and the Classic fonts' OFL), each font's answer names it in a `Link: rel="license"` header, and
   the pages' style says where it is;
   every page is rendered at its notebook's page size (`store_read_page`), whichever Kindle
   renders it, and `X-Page-Size` says that size. The
   Effects studio (`web/studio.js` + `.css`, embedded at build time) rebuilds a page in the
   browser from its `?layer=paper` and `?layer=ink` renders: background, then lines and ink
   composited over it with each layer's darkness as alpha, then tone, warmth, tint,
   brightness/contrast, crop and scale. Each step is one ImageMagick 7 operation computed with
   ImageMagick's own math, and the page prints the equivalent `magick` command;
   `tests/studio_check.js` (run by `make check` when node and magick exist) compares the two.
   The QR code (`ui_qr` in src/qr.c, in UI_SRC so mkicon's link is untouched) uses ECC M, raised
   when that costs no size, and at least version 3, so every IPv4 share URL is the same 29x29
   symbol. Modules are whole pixels (10 to 16 px in the Share layout, 16 px on the Scribe) in a
   4-module quiet zone, pure 0 and 255; under Invert it is drawn as its negative, because the
   inversion happens at display time. It holds the first wlan* address (`net_ipv4_list` orders
   wlan*, then en*/eth*, then others, then usb*), the very string shown in big type: the launcher
   opens the port on wlan0 only. The other addresses get an "Also:" line each, and with no Wi-Fi
   address the Wi-Fi icon stands in for the code. Landscape puts the code on the left and the
   text, counter and buttons on the right. The screen checks its own layout as it draws:
   `draw_line` logs "share: layout: a line is cut to fit (W px wide, room for R)" when a line is
   wider than its column (font_draw_centered would shorten it with '...'; only the simulator adds
   the line's text, which may be the address), and `check_layout` logs any part (the code or the
   icon, the text, the counter, Done, Retry) that leaves the card or overlaps another, with both
   rects. tests/share_check.sh fails on any such line over 1, 2 and 3 addresses, USB only and
   none, in both styles and both orientations.
   grimoire.log goes to public bug reports, so the Share screen never logs the address, only the
   interface and the port ("share: QR code for the wlan0 address, port 8765"), and httpd logs a
   folder zip's request as `/folder/<name>.zip`. Only the simulator adds "share: (simulator)
   the code holds http://...", which share_check compares with the code it reads back. For every
   made-up address list, in both styles, share_check also checks that no other line holds an
   address, and its download run checks that a folder zip's request leaves the folder's name out.
   **Live view** (2.0.0-beta.5) is the same server's other owner (`httpd_acquire`/`httpd_release`:
   the server runs while the Share screen or Live view keeps it; every route but `/live` and the
   fonts needs Share, and answers 403 "Open Share on the Kindle to download." while only Live view
   runs). Share's Live view button turns it on and shows the pairing card (the Share screen in its
   live mode): the address of `/live`, a QR code of `/live/pair?t=<token>` that pairs the phone that
   scans it, and a six-digit code a computer types (pair.c: single use, a new one after five wrong
   tries and a 30 s lock, sessions of 128 random bits in an HttpOnly SameSite=Strict cookie, all
   forgotten when Live view stops). The card closes by itself once a browser pairs.
   While Live view is on, `app_flush` and `app_press_feedback` copy each rect they present into a
   shared frame (`live_push`: a memcpy of the rect, before the toast is drawn, so neither the toast
   nor the chip is ever in the tiles; the toast comes as a layer of its own, below, and the chip not
   at all) and mark its 64 px tiles, for each viewer slot. A paired
   `GET /live/stream` is handed to a viewer child (two at most; `live_take_viewer`), which owns the
   socket: it takes its marks, compares the tiles with what it sent, sends each stretch of changed
   tiles in a marked run as a gray PNG (a row redrawn whole for one tile sends that tile) and a
   batch end, at most about 30 batches a second, a ping after 15 s idle. A slow browser only lets
   the marks pile up; the pen loop never waits. The socket itself holds little, so a busy link
   never fills with pictures already out of date: a 64 KiB send buffer, at most 32 KiB not yet
   sent (TCP_NOTSENT_LOWAT), and a batch starts only while the socket is writable and holds under
   48 KiB, sent or not, unacknowledged (SIOCOUTQ; SO_NWRITE in the simulator). Until then the marks
   wait and gather, and the batch that goes reads the frame then: the newest pixels go, the ones
   between never. A browser that takes none of it for 10 s is gone. While the pairing card is up
   the state is LIVE_PAIRING and nothing is sent: the card's code never reaches a stream (the
   viewer checks the state again after copying each run, and the app sets the state before the
   card is drawn). Asleep
   it is LIVE_ASLEEP (the sleep screen is never pushed); a turn bumps the screen's epoch, and each
   viewer sends a new hello and every tile. The state frame also says whether Grimoire's colors are
   inverted (`live_set_invert`, from settings.invert at every tick: the frame holds the screen as
   drawn, since the inversion is applied as it presents) and the front light's warmth
   (`live_set_warmth`: `light_warmth()`, as read once at Grimoire's start or as the Display sheet
   last set it, at every tick, so the main loop never waits on lipc for it; 255 without warm light);
   every stream starts with one. The browser's picture follows both until its own Invert colors
   switch or Warmth slider says otherwise: inverted, the whole page is black; warmth tints the
   picture's light (the paper, or the ink when inverted) from white at 0 to 2400 K at 24, in even
   steps of mireds, in the pixels so a recording has it. Its Brightness slider (10% to 100%,
   remembered by the browser in localStorage, never sent to the Kindle) dims that light the same
   way, warm or not: black stays black, and on transparent paper only inverted ink has light to
   dim. A slider's step only asks for a frame, which draws the whole picture once however many
   steps came, and nothing sets a slider a pointer holds: a state frame meanwhile changes what the
   Kindle has, not the thumb, and a warmth let go on the Kindle's follows the Kindle's again. The page itself is dark, as every share
   page is (httpd.c's :root colors), around a screen drawn as the Kindle draws it. The canvas on
   the page has a pixel for each of the screen's and is filled by averaging (web/live.js present():
   each pixel the alpha-weighted mean of the area of the full-size picture it covers, for the rect
   that changed): the browser's own scaling, CSS or drawImage at any quality, picks pixels, and
   1 px ruled lines came out bright, dim or gone (measured in Chrome at 567 x 757: each line's ink
   0 to 255 that way, 155 to 156 averaged, as the exact average's 156). The pen is drawn over the
   picture, never in it. Each pen event's place (away, hovering, touching; never asleep) goes to
   `live_pen` as it is read (`live_capture`, below), one atomic word in the shared frame (state in
   2 bits, y and x in 15 each), so a sample costs a store; only the pen coming into range writes to
   the tile viewers' wake pipes, and while it is in range each viewer looks again every 33 ms
   itself. On the Kindle the pen service relays the pen coming and going, and where it touches, but
   not where it hovers (no X or Y between the lift and the leaving, in the raw pen log of
   2026-10-26), so while Live view is on the app is handed the raw digitizer's place at each of its
   frames while the pen is near and not touching (`input_hover_hook`, and with fast ink's
   `input_sample_hook` set an IN_PEN_HOVER sample that is never queued, which needs no hover hook):
   the raw axes scaled onto the screen as the pen service scales them (8.4 units to a pixel), each
   as it is until contact frames of the same moment (within 4 ms) show it reversed, and none while
   even the best orientation is more than 8 px from the pen on average (pensync.h); grimoire.log
   names the orientation once it is decided. A tile viewer reads the word with the state, before
   the marks, and sends it after the tiles (frame 6: u16 x, y, u8 state), only when it changed and
   at most every 33 ms, so a place is never ahead of a push before it; a hello or any state but
   awake takes it away (asleep, the pairing card, a turn). It is the legacy cursor now: the page
   follows it only while it has no `/live/pen`, whose samples say sooner where the pen is. The page
   draws a red dot, see-through (55%) while it hovers and smaller and solid while it touches,
   inside a light edge and a dark one so it shows on white, gray, black and inverted pages, on a
   canvas over the averaged one (Show pen, on by default; the Mac simulator never says the pen
   left, as its mouse leaving the window is no IN_PEN_LEAVE, so there the dot stays where it was
   last). Record takes a third canvas, film: the full-size picture with the pen's mark drawn on
   it, kept as tiles and pen frames come (not by animation frames), so recording continues in a
   hidden tab. Picture in picture does not use film (see below).

   **Fast ink** shows what the pen writes in the browser before the tiles can: its samples come on
   a stream of their own (`GET /live/pen`, paired as `/live/stream` is), the page draws a quick
   line from them at once, and the tiles' real ink takes its place as it comes. A pen viewer child
   (two at most, `live_take_pen_viewer`; a browser with both streams counts once in
   `live_viewers`) makes no PNG, keeps a 16 KiB send buffer and a 1 s send timeout, marks its packets low delay
   (DSCP EF; on the Kindle SO_PRIORITY 5 too), which mac80211 and most Wi-Fi drivers send in WMM's
   video queue ahead of the tiles' best effort, runs at the ordinary priority where the tile
   viewers are niced, and sends what came as soon as it wakes: no
   PNG being made, full tile socket or 33 ms between batches is ever on its way. live.h
   (rust/src/live.rs's head) has the version 3 protocol byte by byte. `input_sample_hook` hands
   the app each pen event as it is read, before it is queued, the reads `work_pump` makes during
   long work too, and the raw hover above. `live_capture` (app.c) stores it with its ink style in
   a ring of 512 in the shared frame (`live_sample`: its sequence, the kernel's time, place,
   pressure, tilt, buttons and style; each record stamped zero while it is written and with its
   sequence after, its words atomic, so a viewer that falls a whole ring behind rejects a torn one
   and the writer never waits), which is all the pen path pays: no allocation, no log line, and one
   byte down each pen viewer's wake pipe per read of the pens (`live_wake_samples`). A viewer packs
   every sample that came since its last wake into one frame (64 at most; a backlog goes as a
   few), a style frame before a sample whose style changed.

   That ring waits for the main loop: a sample reaches it, and the viewer's wake, only when the
   loop reads the pens, so a heavy tool (a textured brush whose ink frames take tens of
   milliseconds) held the samples back and let them go in bursts (the owner's readout in Firefox
   Nightly: pen age at paint p50 6.5 ms, p90 64.5 ms, max 203.5 ms; a skipping dot). So where the
   Kindle has the raw digitizer (WacomDigitizer, read without a grab), a pen viewer opens that node
   itself (`raw_open`: never grabbed, each evdev reader has its own queue, so neither the main
   loop's reader nor the pen service misses anything; EVIOCSCLOCKID for the main loop's
   CLOCK_MONOTONIC kernel times; `st_rdev` checked) and sends each frame the moment the node has
   it. The main loop publishes, in the shared frame, what the viewer cannot read itself: the map
   from raw units to screen pixels (`input_raw_pen`: the affine map raw_hover and hover_from_raw
   apply, worked out from three places inside the raw ranges, pressure and tilt ranges, and the
   tilt's turn from calib_tilt; none while the hover orientation is not trusted, the times are not
   CLOCK_MONOTONIC or the pen is the Kindle's), at each tick and as Live view starts
   (`live_set_raw_map`); the capture state after every event and tick and wherever it changes
   (`live_set_capture`: whether quick ink may draw at all, the editor's style for each eraser and
   side button state, and the newest pen event handled); and whether the loop is in UI work
   (`live_set_blocked`, LIVE_CAPTURE_BLOCKED's twin). The viewer decides each frame's ink as
   live_capture does (`live_raw_gate`): a pen-down on the panel, or where nothing draws, is UI,
   and nothing draws after it until the main loop has handled an event at or after it. But the
   viewer runs ahead of the main loop, often by a stroke or more, so a pen-down that comes while
   the loop is in UI work (it is, for a moment, at every event it handles, and for the whole of a
   pen-up's commit) or behind a UI pen-down it has not handled yet cannot be judged when it comes:
   its samples are held (`LIVE_RAW_HOLD`, about half a second) until it can, then go drawn from
   their pen-down or undrawn as UI. Judged as they came, such a stroke lost all its quick ink: the
   page ends a stroke at its first undrawn sample and starts one only at a pen-down. For the same
   reason a stroke once drawing goes on drawing through the loop's UI work, and one broken by a gap
   starts again at the sample after it; the capture state a read finds half written is the one
   before. Without the node, or while the map is withdrawn, the viewer reads the ring as before.

   A sample is known by its identity: the kernel's time of its frame in microseconds (u32,
   wrapping), the same for the raw node's frame the viewer reads and for the main loop's own event
   of it (InEvent.k_us; the simulator's scripted events, which have no kernel time, take the time
   they are captured, kept increasing). The scaled pen that the main loop follows is relayed from
   the raw frames about 0.1 ms after them, well inside a frame's 2 to 5 ms, so its event stamped t
   covers every raw frame stamped t or before and no later one: the tiles' watermark, an identity
   now, retires exactly the quick ink of the raw frames whose ink the tiles hold. Measured headless
   (tests/live_pen_stall.py: a feeder writes a frame every 4 ms to both stand-in nodes while the
   main loop is held 60 ms after each read), frame to browser: the ring p50 61 to 70 ms, p90 113 to
   115 ms, max 128 to 129 ms; the viewer's own reader p50 0.1 ms, p90 0.2 ms, max 0.4 ms, every
   frame delivered.

   The style is what the editor would draw (`editor_live_style`): the tool, its width range on the
   screen at the zoom, its pressure curve and opacity, black or white ink, the stroke eraser (which
   shows only its pen: the samples cannot say which strokes it takes), the page's clip and the
   panel, where no quick ink goes. None while a sheet, the Pages view, the Library or any screen but
   the editor is up, on a read-only page, while adding a link or pinching; none for a pen-down on
   the panel or a menu and the rest of its gesture (a queued UI contact holds the samples after it
   off until the app has handled it); and none for what a pump reads while a key, the power button,
   sleep, waking or a screen's own UI work is handled, as that work may turn the page.

   Two epochs. The screen's moves on at a start and a turn, the only times the tile viewers send a
   hello and the picture starts again from white. The ink epoch moves on whenever ink drawn before
   can no longer join what comes (`live_reset`): a turn, a page turned (`go_to_page`), a screen
   changed (`app_switch`), a pinch begun, sleep, waking, and the pairing card coming or going. The
   pen viewers say so with a hello, and the page clears its quick ink; a page turn costs only the
   tiles that differ, as before fast ink. `app_flush` hands `live_presented` the newest pen event a
   screen has finished handling (`App.live_processed`), with the ink epoch, once every pixel it
   dirtied is in the frame; never the ring's head, which a pump reads ahead during long work. A
   tile viewer reads that watermark before it takes its marks and sends it with its batch end (in
   one of its own when no pixel changed), so every pixel it vouches for is in that batch or an
   earlier one. A batch cut short (the state or the screen's epoch moved on, or a PNG could not be
   made) vouches for nothing, and a PNG with no memory for it puts its marks back for the next wake,
   at the batches' pace, never at once. The page draws quick ink only over a picture of its ink
   epoch (the newest painted batch's), so a page turned shows none over the old page, and drops a
   stroke's quick ink up to the sample a batch names once that batch's tiles are painted, in the
   same animation frame, by identity, never by the millisecond (several samples share one). A gap
   the kernel reported, a ring overrun or a reconnect breaks a stroke, and only a pen-down starts
   one: a browser that joins mid-stroke gets the newest place without its pen-down. The
   history is 2048 segments at most while the tiles fall behind; there is no prediction. A wake
   costs a byte only when the viewer has none on its way (a flag in the shared frame, which it
   clears after draining its pipe), and each kind is woken only for its own news: the tile viewers
   for pixels, the watermark, the cursor, the colors and the light; the pen viewers for samples
   and the ink epoch; both for the state and a turn.

   The quick line is round, its width and opacity following the pressure curve, in the tool's own
   shade (brush.c's look_of: the highlighter's gray, not black) as the picture's mapping shows it
   (inverted, the warm light, transparent paper); a see-through stroke is drawn whole and laid over
   the page once at its opacity, so its overlapping segments never add up to black over the writing
   it highlights. White ink and the precise eraser draw the paper's color (black while inverted;
   on transparent paper they take quick ink away). Nibs, grain, smoothing, tilt, the paper white
   ink brings back and the stroke eraser are the tiles'. Record takes the picture and the pen's
   dot, never the quick ink. Document PiP and the pop-out keep the same quick-ink canvas as the
   main view; video PiP draws the quick ink and the dot into its own frames.

   The page plays the samples out at the pace the Kindle read them (Playout): each shows at its own
   time on the samples' timeline (the identities' microseconds unwrapped) plus an offset, the least
   this computer's clock has run ahead of the samples over the last 4 s (the quickest path from the
   pen), plus a delay: the 90th percentile of how late the last 120 came and one sample's spacing
   more (so the sample after the clock is there to glide to), at most 20 ms, rising at once and
   falling slowly. A pen moving 1 px every 4 ms whose samples come in bursts every 20 ms steps
   from frame to frame at 60 Hz with a spread of 1.86 px drawn as they come, and of 0.00 px played
   out, 20 ms behind (tests/live_check.js). A burst within it draws as a smooth line, the
   segment that the clock falls inside cut where it falls, and the dot glides between the two
   samples on either side of the clock (only between samples of the same state, close in time: no
   glide across a lift or a gap). The latency readout shows the delay (Playout delay), and a
   sample's age counts as it shows. In a hidden tab (no animation frames) a recording and Picture
   in picture take the newest place at once. The dot's color (five presets and the browser's color
   picker) and size (small, the default and smaller than before, medium, the old size, or large)
   are remembered in the browser (localStorage, failures ignored).

   The editor's panel and the clock and battery corner are layers of their own (frame 9: u8 which,
   its rect, its PNG; w 0 when it is not on the screen), shown over the page in the browser by
   default and switched off each by its own switch (Show toolbar, Show clock and battery,
   remembered). The frame holds the page under the panel: app_flush pushes the rect a.screen
   presents, then composes the part of it under the panel again without the panel
   (`editor_live_under_panel`: compose with the panel left out, pushed, the pixels put back) and
   copies the panel into its layer (`live_layer`). The layer is the screen where the panel is, as the
   Kindle shows it: with a menu, sheet or bar up beside the panel it is the panel, and where one covers a
   part of the panel or all of it, that part of the menu too, while the tiles there hold the page and the
   menu without the panel (2.0.0, issue #16: the layer went whenever a menu was up, so the browser lost the
   toolbar beside the Display sheet until it closed). It is empty where the panel is not drawn (the Pages
   view, the Graph and the notebooks' browser over the screen) and while Settings is over the notebook, whose
   screen, the panel's strip beside it included, the frame holds whole (it is drawn again whole, so no part of
   it is composed without the panel).
   A present that reaches the panel's rect copies the layer again, so it follows the menu over it. The
   corner, an overlay never in a.screen, is
   copied as status.rs paints it, and taken away when it goes. The tile viewer sends a layer that
   changed after the batch's tiles, whole (Seq: odd while it is written), and every layer again
   after a hello; a turn takes them away until the turned screen's flush tells them. The page keeps
   the tiles on a canvas of their own and draws raw as the page with the layers that show; the quick
   ink keeps off the panel only while the panel shows. The Kindle's own screen is unchanged.

   The toast is the third layer (2.0.0-beta.2, LIVE_LAYER_TOAST; the owner: "Enable toasts on the live
   view display. they don't show up now."), drawn over the other two and always shown: there is no
   switch and no setting. As `app_flush` draws it over a present it draws it again for the layer
   (`live_toast_sync`, `live_layer_drawn`), so the browser has its place and its look as the panel has
   them. Its pixels have alpha (gray and alpha, two bytes a pixel, and a PNG of color type 4): the
   toast is drawn twice, into a canvas all black and one all white, and where the two agree the layer
   is opaque, where they differ it is as clear as the white showed through (`live_matte`): outside its
   round (Classic) or pointed (Gothic) ends, and part clear on their anti-aliased edge. So the layer
   holds the toast alone, never what is under its ends, and the browser composites it over whatever it
   shows there: the page, or the toolbar and the clock corner as its own switches say (with Show
   toolbar off the toast's ends show the page, not bits of the hidden toolbar), and never the live
   chip, which is not in the frame. Over the same picture the browser's result is the Kindle's, to a
   unit of gray on that edge. The cost while Live view is on: two more draws of the toast per present
   that reaches it (about 0.1 ms for a one-line toast and 0.45 ms for the widest two-line one on the
   build Mac), and none while it is off. The layer follows the panel: a present that draws the toast
   tells it (moved by `toast_follow` or a turn, the new rect; another toast in its place, the new
   pixels; the same rect and pixels, nothing), one that goes out without it (its time up,
   `app_toast_dismiss`, a redraw) takes it away, and one away from it leaves it as it is, as it stays
   on the panel. A turn takes it away until the turned screen's flush, and a screen switch draws it
   again over the new screen, as on the Kindle. While the state is not LIVE_AWAKE nothing is streamed,
   as before, and the toast is kept out of the frame too: `live_set_state` takes it away as the state
   leaves LIVE_AWAKE (the sleep screen has no toast; the browser drops its own with the state frame,
   as it does the pen), and `live_layer` tells a toast as none while the state is not LIVE_AWAKE (and
   `live_layer_drawn` does not draw it then), so a toast drawn over the pairing card is never in the
   frame for a viewer to send once the card closes; one still up then is drawn again by the closing's
   full redraw and comes as it is. No toast carries the pairing code (pair.rs and share.rs raise none;
   the code is drawn only on the card) or the Kindle's passcode (the Kindle's own keypad, while
   Grimoire is asleep and draws nothing). The viewer checks the state again after copying a layer, as
   after a run. The panel's and the corner's buffers in the shared frame are w * h bytes each; the
   toast's holds the screen's longer side times the tallest toast (`ui_toast_max_h`: two one-line
   boxes, 220 px at 300 dpi) at two bytes a pixel, about 1.1 MB on the Scribe (1860 x 2480, 1.2 MB on
   the larger one) where a gray w * h buffer like the others would be 4.6 MB; a shared anonymous
   mapping takes memory only for the pages written, so the frame costs at most the biggest toast
   shown, about 0.75 MB for a two-line one sideways and 0.1 to 0.4 MB for a usual one. The main loop
   needs the two canvases for the draws (one byte a pixel each, the toast's size) only while it tells
   the layer. A browser that does not know a layer id leaves it out (`i < layers.length`), so a page
   from before it shows no toast and nothing else changes, and the hello's version stays 3.

   The page works per animation frame: a batch read only unions its rect into what waits, and the
   next frame composes it once (a burst after a Wi-Fi stall is one compose), shows it, draws the
   changed rect where the picture is and retires the quick ink its batches vouch for. A hidden tab
   has no frames, so its work waits and runs once on return; only a recording composes at once.
   The canvases read back each batch (page, raw, shown) are `willReadFrequently`, so they stay in
   memory and nothing goes to the GPU and back; areaAverage keeps its span tables and buffer
   between calls. A resize lays out once a frame, makes no canvas again while the size holds,
   scales the picture with the browser while the resize lasts and averages it exactly 150 ms
   after. The size engine (Fit, Fit width, or k device pixels to each Kindle pixel, 25% to 200%,
   remembered in localStorage) never makes a canvas larger than the Kindle's screen: above 100%
   the browser enlarges it with `image-rendering: pixelated`.

   Picture in picture takes the best tier the browser has. Document Picture-in-Picture (a secure
   page only) and, without any, a pop-out adopt the live picture alone (its stage) into their
   window and copy only styles; the original tab keeps a placeholder, the controls, the streams and
   the JavaScript, and draws nothing: animation frames, size and pixel ratio follow that window,
   which renders 1:1 at its own device pixels. Closing it returns the same picture. Video PiP
   (Safari, Chromium on plain http; Firefox there through its own button on the video) floats a
   video of a canvas of its own sized to the PiP window's pixels: the picture averaged into it, the
   quick ink and the dot drawn over it, and `captureStream(0)` with `requestFrame` only when
   something changed. The page's view is off meanwhile and frames come from a Worker's timer as
   well as animation frames, since a hidden tab has none; the held eraser's lease renewals use that
   timer too. While the tab is hidden (behind the floating window, or another tab in front) a frame
   is also drawn as soon as a network read asks for it, in a microtask, since Firefox Nightly 161
   slows every timer of a hidden tab, a Worker's too, to once a second (measured in headless
   Nightly: the picture changed once a second and the ink came 0.45 s late at the median, 0.9 s at
   p90; now 1 ms and 2 ms, and the video shows 59 frames a second instead of 1, with
   `tests/live_pip_bench.js`). A tile batch, a new stroke or a change of the pen's state draws at
   once; the pen merely moving on draws once 8 ms at most and waits for its next packet otherwise
   (it keeps sending while it is near). Those frames draw all the ink that has come and the dot at
   the newest sample, not the playout's paced clock, as there are no frames between packets to
   pace. A frame never asks for the next this way, so it cannot spin. With the tab shown, animation
   frames draw video PiP as they draw the page, and the ticker stands in only when none has come
   for 30 ms (it fires after 34): before 2.0.0-beta.2 it added a frame between every two, so PiP
   drew and captured about 120 frames a second to the page's 60. Each frame draws again only what
   changed (where the last frame laid the quick ink and the dot, what of the picture changed since,
   where they go now; all of it after a refit or a new window) and asks the capture for a frame
   only then; out, base and the see-through ink's scratch canvas are in memory
   (willReadFrequently), so a captured frame is never read back from the GPU. The owner measured
   the pen 15 to 23 ms later in a large PiP window than on the page, growing with the window: at
   the Kindle's 1860 x 2480 every frame filled 4.6 million pixels and the capture took them all,
   120 times a second. Headless Firefox draws canvases in software, where that cost 2 ms a frame
   (now under 1, at 60 a second), and there PiP's pen age at paint is within 2 ms of the page's at
   every size; a piecemeal frame matches the same picture drawn whole pixel for pixel
   (`tests/live_pip_bench.js`). No second client, stream or watcher is made in any tier. A
   recording keeps its own size independently.

   Monitor mode (M, or its button) fits the page, fades the controls rail until the pointer moves
   or keyboard focus reaches it, and asks for full screen when chosen; the browser remembers it (storage that
   fails is ignored). Latency (its switch in View settings) shows two ages at the animation frame that draws them,
   p50, p90 and the largest of the latest 1000: the pen's quick line, from its sample's Kindle
   time, and the page image, from the time of the newest sample its painted batch vouches for (the
   Kindle's own handling, rendering, PNGs and the network all in it); with the clocks'
   uncertainty: of eight paired `GET /live/time` requests the one with the smallest round trip is
   taken, half of it the uncertainty, again every 30 s. These are software estimates, not when a
   monitor lights a pixel: a 240 fps video of the pen and the monitor together is the real check.
   The pen stream follows the tile stream: it starts once a tile hello says the Kindle streams,
   retries as the tile stream does (500 ms, doubling to 8 s), and after a 404 (Live view off, or a
   Grimoire without fast ink) or a bye waits for the next tile hello. A page of another protocol
   version than the Kindle's (a tab left open across an update) loads itself again, once a minute
   at most.

   Record makes an MP4 wherever the browser can (the owner: "absolutely an mp4"). MediaRecorder's
   own first (H.264, the first of avc1.42E01E, avc1 and plain video/mp4 that isTypeSupported takes;
   Chrome raises the level itself, 5.0 at 1860x2480, measured in Chrome 156; Safari takes plain
   video/mp4). Firefox's MediaRecorder writes only WebM and Ogg (Nightly 161's XUL has no MP4
   writer), but its WebCodecs VideoEncoder makes H.264 (macOS: VideoToolbox), so there the page
   makes the MP4 itself (CodecRecorder): Baseline H.264 (no B frames, so no reordering table),
   asked of VideoEncoder.isConfigSupported at each hello's size, through filmChoices: the screen's
   own size, then smaller even ones (a hardware encoder may take no side over 2304 or 1920 px; the
   owner's Firefox Nightly 161 took none of the old probe's three Baseline strings at the screen's
   size in the length-prefixed form, and said Record (WebM)), each with the
   length-prefixed form and Annex B (whose parameter sets go to avcC, and whose NAL units become
   length-prefixed samples), the browser's own choice of hardware, then software and hardware
   outright, Constrained Baseline before Baseline at levels 5.1, 5.0, 4.2 and 3.1; an encoder that
   fails once it began is struck off and the probe goes on past it. The button says which it
   makes, Record (MP4) or Record (WebM), plain Record while the probe is out, and its tooltip the
   codec and size; a frame taken from film
   once the code that changed it has run (a microtask, not an animation frame, so it goes on while
   the tab is hidden), at most 15 a second, a key frame when 2 s have passed since the last; at Stop
   the encoder is flushed and mp4Boxes writes ftyp, mdat (the chunks as they came) and moov (stts
   from the frames' own times, 30000 ticks a second, each frame lasting until the next, stss, stsz,
   stco, co64 past 4 GB). Only a frame per change, so a still screen is one long frame. Measured in
   Firefox 158 headless at 1860x2480: Constrained Baseline at level 5.0, every frame decoded by
   ffmpeg and by AVFoundation (what QuickTime plays with). WebM only where neither can (the button
   says "Record (WebM)" and why). Transparent paper records as an MP4 too, its paper drawn in: an
   MP4 has no alpha (Chrome's clear paper came out black without it). film keeps its first size for
   the whole recording, a turned screen fit whole inside it: Chrome's MP4 frames after a size change
   came out corrupt (its WebM changed size mid-file). Viewers end with a bye when Live view stops
   (Stop on the card, 10 minutes without a viewer, Grimoire leaving: `app_shutdown` stops them
   before anything else, so no export child inherits a socket and the headless runner never waits
   for one); on Linux (and in a build with the `linux-kernel` feature, PORTING.md) they also have
   PR_SET_PDEATHSIG, and everywhere they end once their parent has gone.
   An icon-only chip says Live view is on: in the top right corner (inside the 50 px margin) on the Library,
   Share and the other screens, and beside the editor's panel on a notebook page (and none while a menu is
   in front of it); it is overlaid at the present like the toast, and the screen guard skips it
   (`display_skip_overlay`, moved with the chip). Auto-sleep waits while a computer watches. The log names no code,
   token or `/live` query; only the simulator logs the code and the viewers' pids, for
   tests/live_check.sh, which pairs as a browser, reads the stream (tests/live_stream.py, which
   decodes the PNGs itself, and the pen frame for the place its script left the pen hovering),
   refuses a third viewer, then reads the pen stream while its script (tests/live_fast.qs, which
   the runner's `hold PATH` holds until the pen stream is read) opens a notebook, draws a stroke and
   taps the panel and a menu: `/live/time` and `/live/pen` need pairing, the pen stream's hello and
   reset, the stroke's samples with pressure and its pen-down, none of quick ink on the panel or a
   menu, each frame in the ink epoch of the hello before it, no tiles on it, and a batch end that
   vouches for the last sample in that epoch. It checks the browser's frame reader on the same bytes
   (tests/live_check.js, with the page's pen, film and format math, the quick ink's model, colors
   and drawing, mp4Boxes read back, CodecRecorder on a stand-in encoder, and, where ffmpeg has
   libx264, a real H.264 stream put in an MP4 that ffmpeg must decode to the stream's own frames at
   their times), runs the page itself on DOM and canvas stand-ins (tests/live_browser_check.js: the
   quick ink painted while PNGs decode and retired by the batch that holds it, the ink epochs in
   either order, the pen stream's states, Monitor mode, how the pen stream retries, and the Warmth
   and Brightness sliders: never moved while held, one draw a frame, brightness composed with
   warmth, inverted colors and transparent paper and remembered), and checks
   that no viewer outlives the app. test_live (rust/tests/test_live.rs) checks the ring, the frames
   and the watermark against the viewer children over socket pairs.
2. **SSH / rsync** - `tools/grimoire-pull` (Mac) rsyncs `root/notebooks` from the Kindle
   (USBNetwork or any sshd on the device, host from `$GRIMOIRE_HOST`, default `kindle`), then runs
   the host build of the same renderer, `grimoire-export`, to produce
   `~/Grimoire/<folder>/<notebook>.pdf` + `pages/NNN.png`. Incremental; renders only what changed.
   `grimoire-pull --http <ip>` uses the share server instead (curl), no ssh needed.
3. **USB cable** - with `mirror_pdf` on (default), closing a notebook writes
   `/mnt/us/grimoire/PDFs/<folder>/<name>.pdf` from a niced background process (bgjob.c), so
   the UI never waits on a render. Plug in; they're in grimoire/PDFs. (Not in documents/: the Kindle indexes every PDF there, and each one made its home screen redraw on top of Grimoire.)
   Exports still queued at exit go to a detached child (`bg_detach_rest`), which waits for the
   running one and writes the rest after Grimoire has gone. `app_shutdown` calls it after the
   screens' `free_`, because `editor_free` closes the open notebook and so queues its PDF (leaving
   straight from the editor: the 4 s hold, a Kindle that stays locked, a signal).

## Folders

One level. A notebook's `folder` field ("" = top level). The library shows folders first as
cards; tapping one lists its notebooks (with a back button). New notebooks are created in
the open folder. Card menu: Rename, Move to folder (pick existing / new via keyboard / top
level), Delete. A folder's menu: Rename folder, Move folder (the same list, less the folder itself
and the folders inside it; it goes with all it holds, and its notebooks' mirror PDFs follow),
Remove folder (only an empty one). Folders sort by name with accents folded (`cmp_name` in store.c: Latin-1 and
Latin Extended-A letters compare as their base letters, ß as ss, æ as ae, œ as oe, ĳ as ij, þ as
th, combining accents dropped), so Álgebra sorts among the A's; names that fold equal go by their
bytes. A name, folder or folders.ini line longer than 95 bytes is cut before the UTF-8 character
that would cross the limit (`clean_line`).

## The home: its header, app squares and rules (2.3, issues #319, #332)

`library.rs` `draw_base`, with the kit's pieces in `globalui.rs`. Every band under the header is placed by one
function from the band above it (`apps_top`, `title_rule_y`, `filters_top`, `section_break_cy`, `hair_rule_y`,
`grid_top`; at the foot `fab_rect`, `foot_rule_y` and `pager_rects`), and the drawing, the hits and the
scenarios' `library.home.*` keys (docs/SIM.md) all read them, so a tap lands where its control is drawn, upright and
sideways, at every status bar size. The layout is the same in both themes and in a folder; the status bar's size
moves everything under the header with it, and upright the cards stay two rows at every size.

- **The header** is the one header (`gui_header`): the title (in a folder Back and the folder's name), then Search
  and Settings at the far right. Nothing on the home opens What's new.
- **The app row** is even squares (`gui_app_square`, `app_row_slots`, `home_row_squares`): 176 px at 300 dpi, as many
  as fit between the margins with at least 40 px of paper between two, the same whole number of pixels between every
  two, the row centred so its first square starts at the left margin and Show All, always the last square, ends at
  the right one. An app's icon is drawn in a box a whole multiple of 64 px (`gui_app_icon_side`: 128 at 300 dpi), so
  a package's 64 px icon is scaled by whole pixels. The Apps page lays its launchers out in the same columns.
- **A long name** (`gui_app_label_fit`) is set whole where two lines can hold it: one line at the small size; else one
  line at a smaller size down to four fifths of it where the face has sizes between (Classic's faces; Gothic's pixel
  face has none); else two lines at the small size, broken at a space or between CJK characters. A name has the row's
  step to fill, centred on its square; in the first and last columns only as much as stays inside the margins
  (`launcher_label_w`), so a long name there takes the smaller size or the second line sooner. The row keeps two
  lines' room under every square; a launcher's hit is what `gui_app_square` drew, its square and the box its name's
  lines take (never wider than the step), so a tap on any letter lands on it and a press covers the whole name. A name
  two lines cannot hold is broken or cut by font_draw_wrapped, which tells the fit check (make l10n-check runs every
  language and style).
- **The rules** (`gui_title_rule`, `gui_section_break`, `gui_hair_rule`, `gui_foot_rule`), each in the paper between
  two parts, the title rule and the foot rule from the screen's left edge to its right (#337, the owner: "The outer
  ones at least need to go all the way across the screen") and the two between them from margin to margin, the
  section break's lozenge on the screen's centre: under the header the title rule (Gothic: 4 px black, 5 px of paper, 2 px black;
  Classic: one 3 px line), as much paper over it as under it; between the app row and the sorting line the section
  break, centred in the paper between the foot of the row's lowest name (one line or two) and the chips, which do not
  move with it (Gothic: the divider under a Gothic sheet's title, a 2 px rule broken by a 16 px lozenge between two of
  8, `ui_ornament`; Classic: one plain 2 px line of gray 102, a panel level darker than the light rule, no dots, which
  a screen that pages could take for page dots); under the sorting line the light rule, 2 px of gray 136 (a panel
  level) in both; and over the foot the title rule turned over (Classic: one 3 px line), placed from the + button so
  40 px of paper stay between them. No mark lies in a hit's rectangle, so a press's fast refresh (black and white
  only, `app_press_feedback`) never sends one; they change only when the whole home is drawn again.
- **The foot**: the page arrows and "Page N of M" stand on the + button's centre line. The + button
  (`gui_fab`) is Gothic's carved black square and, in Classic, a black rectangle with the theme's round corners
  (`gui_radius`), the same size; an app's `fab` (docs/APPS.md) is drawn by the same function.
- **The cards**: a card's picture (a notebook's page, a folder's picture) is held to the frame's shape, Gothic's cut
  corners or Classic's round ones: `card_frame` paints the paper back outside the shape (`ui_frame_outside`) before
  the outline, so nothing of a picture shows past the frame.
- **Back from the All apps page** (2.4, the owner on 2.4.0-beta.1: "Apps --> About ... Press back from this menu and
  -- it instantly takes you "back" to the SETTINGS menu when the previous menu was actually the apps menu", then "yes
  apps tiles should return to apps"). What the page opens returns to it on Back: What's new and About (its foot
  links), Files, Share, the Package Store and an installed app (its tiles); the package manager (Manage apps...) did
  already. One flag, `LibraryState.apps_return`, says so: `home_app` sets it after a tile or a link opened from the
  page (`modal == Apps` as it was tapped) and clears it from the home row; every other way in clears it (the files
  action and the Files card through `files_open_place`, Share from the + button or Live view through `share_open`,
  Settings > System > About through `H_SET_DEVICE`, the first start's What's new, `home_go`); a Back takes it.
  - The Backs that return: Files' Back at its root (its header's Back, Esc, the device's Back; at a home inside Files,
    the page rather than Exit Grimoire?) in `files_close`; Share's Esc in `share_back`; the Store's Esc and the device's
    Back (`packagestore.rs store_back`, `store_backed`; its list has no Back arrow, its X alone as Share's, and a
    package's Back arrow is still its list); an installed app's Back (APP_LEAVE_ACTIONS' SHORTCUT_BACK,
    app.rs `app_shortcut_action`), while Home and the system swipe go home; About's Back (`H_DEVICE_BACK`), What's
    new's Back and Esc (`about_back`). Each lands on the page as it was, on the same page of launchers
    (`library_back_to_apps` for the screens that are not the Library's sheets).
  - What closes completely still does, and clears the flag: an X (Share's, the Store's, Settings', What's new's), Share
    stopping or a browser pairing, an app closing itself or failing (`library_app_closed`), an import started from
    Files.

## Swiping the Library's and Files' pages (2.4, issue #440)

The owner: "why not use normal swipe navigation for the main menu? And the files menu for that matter?" One finger
swiped left across the Library's cards is the next page, swiped right the previous one; Files' rows (and Covers
tiles) turn the same way. Both are paged, never scrolled, for the e-ink panel, so a swipe turns exactly as the arrows
do: `turn` (the cards' thumbnails freed, the whole home drawn again, one Ui refresh) and `Browser::turn_key` (its
pager's turn and redraw). At either end nothing is drawn: no page, no flash.

- **One swipe, the notebook's.** `ui.rs` `PageSwipe` runs the finger through fingershape.rs as a notebook's page does
  (`fs_begin` at the landing, `fs_add` per move, `fs_finish` at the lift, no point added at the lift, which repeats the
  last move's place). A swipe is `FsLift::Swipe` under `FS_GATES`: at least 8 frames, a box of 20 mm and a path of
  30 mm, straight within 15%, then 30 mm from landing to lift (`swipe_mm10`) within 600 ms (`swipe_ms`) within 30
  degrees of the axis (`swipe_tan_x10000`). A finger that rests before it moves (past `lead_ms`) or pauses is no
  swipe. The Pages view keeps its own lighter flick (pagesview.rs `flick`, 12 mm), which this does not change.
- **One binding, the notebook's.** The swipe acts through gestures.ini's `touch.1.left` and `touch.1.right` (built in:
  Next page and Previous page) under the Gestures setting (`library.rs` `swipe_action`). Next page and Previous page
  turn the list; another bound action is done where the place has it, as that place's two-finger gestures are
  (the Library: index-map, files, home, `library_gesture_action`; Files: files and home), and anything else does
  nothing. A swipe bound to nothing, a swipe up or down, and any swipe with gestures off are not taken: the lift goes
  on to the tap handling as before. A bound gesture therefore wins over the page turn, as in a notebook.
- **Where.** The cards' area (`cards_area`: screen edge to edge between the light rule and the foot rule), on the
  Library with nothing over it; Files' list (`Browser::swipe_area`, recorded by its draw: between the path band and
  the pager's rule) with no card, question, Go to sheet or rename keyboard over it. The header, the app row, the
  chips, the pager and the + button never start one. Files in pick mode (over New notebook, the Templates or the
  Font sheet in the Library) is the same browser and turns the same way; the editor's picture pick does not.
- **Taps and holds.** `library_swipe` and `files_swipe` see every contact before the tap handling and take only a
  lift that was a swipe with an action. Such a lift lets go of the card or row it began on (nothing tapped), so a
  swipe that begins and ends on one card no longer opens it. A tap never leaves the 6 mm slop, so it is never a
  swipe. A card's hold (its menu, `HOLD_MS`) and a row's hold (its card) need a still finger, and a swipe moves
  within the 400 ms lead; a hold that opened a menu or card first takes the lift (the swipe is dropped). The Library
  has no drag of cards.
- **No pressed look where a swipe can start (issue #469).** A card's cover and a row (or Covers tile) of the Library's
  Files show nothing at the touch: no invert, no DU. The look comes before anyone knows whether the finger taps or
  swipes, so every swipe flashed the cover it began on (the owner: "it's visually disruptive and frustrating to
  activate if you intend to swipe after your tap - it can just be silent there like it is when one finger pressing
  in pages view"). They are quiet for the pen too, as the Pages view's tiles are (pagesview.rs: `PG_OPEN` and
  `PG_TOGGLE` take no `app_press_feedback`): the tap opens what it is on and the hold opens its menu or card, each
  drawing what follows. `library.rs` `press_shows` leaves out `H_CARD`; `Browser::pointer`'s `swipes` (true from the
  Library's `files_event`, false from the editor's picture pick, whose rows no swipe turns and keep the look) leaves
  out `B_ROW`. A card's "...", a row's "...", the arrows, the chips, the + button and every other button keep their
  look.
- **Pen, palm, fingers.** Only a TouchDown arms it. A pen contact, a palm-sized contact (`TOUCH_F_BROAD`) and the
  off-screen cancel (a second finger, the pen coming) end it with nothing. Two-finger gestures keep their own path
  (`library_gesture`): two fingers left or right turn nothing in the Library. Pinch zoom is the Graph's only, where
  the cards' swipe is not armed.
- **Ports.** It is decided from the core's touch events (`InType::Touch*`), so any platform that feeds touchgest gets it.

## A notebook's status bar, the toolbar above it, and one size of text (2.3, issue #337)

`globalui.rs` `gui_status_bar_transparent`, `gui_status_groups_layout`, `status.rs`, `editor.rs` `compose`,
`editor_bar_heal`. The bar is the plain one of #225: white on every screen, and in a notebook drawn over the page with
no background. A gray band behind it and, sideways, its items on the desk beside the page ("side mode") were built
and tried on the Scribe and dropped for 2.3 (the owner: "would it be easier to just drop the gray shade and split box
entirely? if that's what we have to do we can try that look again", then "Yes, drop everywhere"): on the panel the
band kept traces of what was drawn onto it or taken off it, which on white do not show.

- **Over a notebook's page.** `compose` draws the bar last, over the page and whatever else reaches the strip, with
  no background, so the page and its ink show through; `status_reserved` stays 0, so the page keeps the whole screen
  beneath it, and ink written in the strip goes into the page and shows at once, its live frames reaching the strip as
  anywhere on the page. A draw of part of the strip repeats the time the whole strip was drawn with
  (`status_bar_time`). The bar is drawn only inside the rect being composed, where the page was just drawn again
  under it: drawn over itself outside it, its text's edges would darken on the screen, and a later refresh of that
  part would show them darker. A screen that covers the page draws a bar of its own (Settings, the Pages view, the
  editor's Display sheet), and the notebook's is not drawn over it.
- **One size of text.** The time, the date and the battery's percent are all at `status_text_px`, the time's size (the
  owner: "make the time and date the same size as well as the batt percentage", "all text in status bar same size"):
  38 px at the medium bar, scaled with the bar's size (35 px small, 45 px large); only the time is bold, the date is
  gray 90 as before and the percent black. The bar's height does not change. The date's box runs from after the time
  to the middle of the screen; on a Scribe upright (1860 px) the widest time of a day and the widest date of a leap
  year leave it at least 485 px to spare in English, Spanish, Japanese and Polish at every size, both themes and both
  clocks (globalui.rs's unit test, which also draws them with the fit check's hook), and the text stands centred in
  the bar with room above and below at every size.
- **The toolbar stands above the bar.** The owner: "the toolbar must be above" the bar. The toolbar (its grip and
  collapse button included) and the popups it opens beside it (the tool picker, the Widgets popup, a pen's quick sizes
  card) are `editor_bar_above`: the bar is drawn round them, never over them. No group of the bar's stands under the
  toolbar, so none is ever cut: a group the toolbar comes within `gui_gap` of in the bar's rows steps aside along the
  bar, `gui_gap` clear of it (`gui_status_groups_layout`: Wi-Fi, Bluetooth and the battery to the toolbar's left, past
  the time and the date too, and the time and the date to its right), and is left out where there is no room for it;
  a popup standing over a group's box leaves that group out while it is up (`editor_status_groups`). Each group's box
  is the group at its widest (`gui_status_group_widths`: the time over every minute of a day, the date over every day
  of a leap year, the right group with every item the device has at every percent; measured once per size, clock,
  theme, font and language), so a group beside the toolbar never moves at a minute. The layout is decided with the
  toolbar where it rests (where a drag of it started, while the drag goes on: the toolbar is drawn over the groups
  then). Where the groups move (the toolbar put down near one, collapsed or grown by a pin, a popup opened over one or
  closed), `editor_bar_heal`, at the next flush, composes the groups' old and new boxes and joins them to that flush's
  refresh in grays; it waits while the pen is near or a stroke goes on (`status_busy`), as the minute does. Their
  controls take a finger there as any notebook control in the top strip does (quick.rs asks `editor_control_at`) and
  the pen as anywhere, and a press look on one is sent whole.
- **Sheets start below the bar.** A sheet's card starts a gap under the bar (`gui_sheet_top`, 20 px: `sheet_rect`,
  `paper_sheet_rect`, the Files Delete question's move), and Custom music, the tallest sheet, 8 px under it
  (musicbuild.rs `sheet_top`), so sideways at the small bar it keeps the rows it had; no sheet stands over the bar's
  items.
- **Hiding it.** A tap on the bar hides it (`status_on` off) and a tap on the top strip brings it back (`status_on` and
  `status_in_notebooks` on), each saved, so the next notebook opened, this one opened again and a restart keep the
  choice; the owner: "make the status bar save the previous setting on/off when in notebooks but still on the first
  time". The first time is a fresh start (`status_on` is on by default) and the first start after an update from 2.2
  or earlier: the version 5 upgrade (store.rs `settings_upgrade`, run after the retired `status_mode` is read) sets
  `status_on` once in a file with a `settings_version` of 1 to 4, whatever it held (0 there was 2.2's corner clock
  turned off); a file at version 5 keeps what a tap saved (docs/FORMAT.md). Settings > Sleep & Clock > Status bar's
  "Hide status bar inside Notebooks" (`status_in_notebooks`) hides it too; its row is on while either hides the bar,
  and turning it off brings the bar back. A tap redraws the screen (`app_redraw`), as before #337.

## What's new, the About sheet (2.0.0; every version's notes, 2.1.0)

`about.rs`. The notes are a file for each version, `docs/whatsnew/VERSION.md` (2.1.0; until then the one
docs/WHATSNEW.md), compiled in, each a small Markdown: `# ` the title, `## ` a heading, `- ` a bullet, other
lines a paragraph, `{signature}` where the owner's signature goes. They are the owner's text, not translated.
Through 2.2 the bat in the Library's top bar (or the name beside it) opened What's new as a card hanging from the
bat: What's new and the version, this version's notes (each heading with its first bullet; notes without headings,
every bullet and paragraph), the signature, Read all and Dismiss. Since 2.3 What's new is a full screen of its own
(`about_draw`: every version down the left, the notes of the one picked at the right). It opens from the Apps
page's What's new (Show All on the home), and by itself once after an update. From #319 the bat stood left of the
home's title and a tap on it or on the title opened What's new; since #332 the home has no bat and nothing on it
opens What's new (the next section).

- **The notes, a file a version** (2.1.0). build.rs lists `docs/whatsnew/*.md` into `NOTE_FILES`, each with
  the date of CHANGELOG.md's `## VERSION (YYYY-MM-DD)` heading (`unreleased` for `(unreleased)`, none
  without a heading), so a release's notes are a new file and its date the changelog's, which the bump commit
  dates anyway; no code lists them. A file there not named for a version, or empty, stops the build rather
  than leave a version's notes out (hidden files are passed over); `the_built_in_notes_are_the_folders`
  checks the list against the folder. `archive` orders them newest first by version (`update_version_cmp`:
  2.1.0, 2.0.0, rc, beta, the numbers compared as numbers) and makes one entry of notes that are the same
  block for block, naming every version that has them ("2.0.0, 2.0.0-beta.2") at the newest one's place,
  with its date. `current` is this version's entry, or the newest when this version has no file; the card
  shows it. 2.0.0-beta.2 has no file: it shipped 2.0.0-beta.1's notes, and its changes are in 2.0.0's. The
  CI's docs-only path counts docs/whatsnew/ and CHANGELOG.md as code, since both are built in.
- **The card ends at a whole note** (the owner's "do the small change", 2026-11-05: the card had cut
  the last paragraph mid-sentence). `card_rows` keeps every line of each block up to the last that
  fits whole above the signature, a heading counting with the block under it; a block that would be
  cut, and everything after it, is Read all's. Only when not even the first block fits whole (a
  paragraph longer than the card's room) does the card show part of one: the lines of it that fit,
  cut at the end of a line, never inside one and never an empty card. The signature always shows. The
  card's room ends at the Library's pager (2.1.0): sideways in Gothic its edge had covered the pager's
  left button and the P of its Page 1 of 1. On the Scribe 2.0.0's notes fit whole upright (11 blocks)
  and to the 9th sideways (it was the 10th in Gothic before 2.1.0). Probes: `library.about.card_blocks`,
  `card_notes`, `card_cut`.
- **Read all lists every version's notes** (2.1.0, the owner, 2026-11-06: "wire read all button to a
  list of each UNIQUE release note, and allow users to easily browse the changes by version - some of
  them are important"). The Library's sheet titled What's new, the bat and the version running under the
  title, then a row for each entry, newest first, framed as the Library's menu rows (170 px, 20 px
  apart): the versions in bold, the one running marked This version (white on a black box beside it),
  the date at the right, and under them the notes' first heading or first line (`summary`: the title
  when there is one; 2.0.0-beta.1's letter has none, so its first paragraph), cut short with an ellipsis.
  As many rows a page as the tallest sheet holds (10 upright, 7 sideways on the Scribe), with the page
  arrows left of Dismiss when they take more (`list_layout`); the sheet is as tall as a page of them,
  placed as a version's notes' sheet is (`sheet_place`, below: 6 rows sideways or 9 upright would have
  ended over the Library's pager). A
  tap on a row shows that version's notes whole on the sheet, on one screen (below): their title as
  the sheet's (else What's new), the version and its date under it, Back at the foot's left, Dismiss
  at its right. Back returns to the list at the page it was left at.
- **A version's notes fit one screen** (2.1.0, the owner, 2026-11-07: "The read all doesn't need text
  that big -- either smaller text for all past messages, or fit all (which i lean toward)", then "The
  note reading itself isn't polished enough"). `note_fit` sets them closer before it sets them smaller.
  At the body size Read all always had, 44 px (`ui_text_size`), it first tightens the leading, from 1.3
  down to 1.15 a hundredth a step, and the gaps with it, to 60% of theirs (`note_look`'s `tight`, 15
  steps); only notes that do not fit the tallest sheet's body whole even at the tightest step down in
  half pixels, to the largest size at which the tightest look fits, and the room that step leaves goes
  back to the leading and the gaps, up to the open look (the most open step that fits, found by
  halving: at one size each step tighter is no taller). The rest of the look scales with the size (the
  headings, the bullets' indent, the signature); the title, the band under it and the foot keep their
  sizes. Each size is tried whole, top down, since a smaller size wraps the lines anew. The floor is
  34 px (`ui_small_size`), the size the card sets the same notes in and the list its rows' lines; notes
  that do not fit even there at the tightest are set at it in the open look and take pages (`paginate`,
  a heading's last line never alone at a page's foot, the page arrows left of Dismiss). None of today's
  do. Gothic's text face, Jersey 10, is drawn in whole design pixels, so its text has two sizes in that
  range: 44 and 43.5 px, and from 43 px down its next size (that of 34 px, two thirds as tall); notes
  that need the smaller size are set in it at 43 px, as open as its room allows (today's in the leading
  they always had, the rest of the room unused). On the Scribe (`library.about.body_px`
  and `lead`):

  | Notes | Gothic upright | Gothic sideways | Classic upright | Classic sideways |
  |---|---|---|---|---|
  | 2.1.0 (draft) | 44 px, 1.3 | 44 px, 1.3 | 44 px, 1.3 | 44 px, 1.3 |
  | 2.0.0 | 44 px, 1.19 | 43 px (next size), 1.3 | 44 px, 1.3 | 41.5 px, 1.15 |
  | 2.0.0-beta.1 | 44 px, 1.3 | 43 px (next size), 1.3 | 44 px, 1.3 | 44 px, 1.3 |

  Gothic sideways has no room for 44 px type: 2.0.0's notes need 1871 px at the tightest and the letter
  1460, of 1320. In Classic's other fonts (2.1, Settings > Font) 2.0.0's notes sideways take 44 px at
  the leading 1.23 in Atkinson, 1.27 in Noto Sans and 1.22 in Literata, the rest 44 px at 1.3. A
  bullet's dot keeps the proportion the card's has to the card's text, by the type's height as it is
  drawn (`dot_scale`): a note at the card's size has the card's dots, at 44 px dots 1.29 times the
  card's in Classic and 1.5 times in Gothic (whose 44 px type is that much taller). `wrap` breaks lines
  at spaces, and in Japanese or Chinese between any two characters (font.rs `cjk`; never before a
  closing mark such as 。 or 」, nor after an opening one), and a word wider than the line (a long link)
  starts a line and is broken between its characters, so the fit, which measures heights, never leaves a
  line cut short. `note_set` keeps each answer for the note, the screen's size, the look and Classic's
  font (each sets the notes at its own widths), so a step on the sheet does not search again and a font
  picked does. What the sheet's edges and title take is ui_sheet's own (`ui_sheet_inner`), so the body
  the notes are fitted to is the body the sheet has at any dpi (two sums of their own had Gothic at
  320 dpi 1 px short, every note on two pages). `sheet_place` keeps the list's and a note's sheet off
  the Library's top bar's buttons and its pager: one that would start across the bar's buttons, their
  icons' tops cut off above its edge, starts at the margin above them, as the tallest sheet does
  (2.0.0's notes sideways in Classic, and the letter in every font but Noto Sans; a sheet that starts
  below the buttons, the bat in sight, keeps its place, as the letter's does in Noto Sans), and one that
  would end over the pager (its rule and its Page 1 of 1, which the sheet's edge would cut through)
  reaches down to the margin. Probes: `library.about.body_px`, `lead`.
- **The keys** (docs/SHORTCUTS.md's scheme). Esc goes back one layer: a version's notes to the list, the
  list to the card that opened it (as the Templates sheet goes back to New notebook; a step, so only the
  list's and the card's places refresh), and the card closes. Enter opens: the card's
  Read all, and on the list the notes of the row marked as this version's (the card's notes); the
  Library's sheets have no highlighted row, so Up and Down do nothing here either. Left and Right
  (`previous-page`, `next-page`) turn the list's and the notes' pages, as their arrows, and a greyed
  arrow does nothing.
- **The refreshes.** Opening What's new and Dismiss refresh the whole screen as every sheet's do (the
  Library's cards may have changed meanwhile). A step on it (Read all, a row, Back, a page, Esc to the
  list or the card) draws the screen again and refreshes only where the card or sheet was and where it is
  now (`about_step`, the union of the two places, in the sheet's refresh, GL16 on the Scribe): the
  Library around it has not changed. `display.presents` shows it (tests/scenarios/z_about_list.qs).
- **It opens by itself once after every update** (the owner's rule of 2026-11-05: "no don't show this
  again, just a "Dismiss" and every update with changes by default has at least a basic what's
  new"). store.rs sets `whatsnew_due` when settings.ini was saved by a Grimoire before (it has
  `settings_version`) and its `whatsnew_seen` names another version; the Library then opens the card
  over itself the first time it shows, and records this version as seen at once. Dismiss, Back and
  Esc close it; the bat opens it again. The box Don't show this again (2.0.0-rc.11 to 2.0.0-beta.2)
  is gone: its `whatsnew_hide` is still read and written back as it was, so those versions keep its
  meaning, but this version never sets it and never reads it for the decision, so a Scribe that had
  the box ticked sees the notes once after the update. Every release comes with its own What's new
  for that reason: tools/release-preflight.sh fails when `docs/whatsnew/VERSION.md` is missing, has no
  notes, or has the release before's notes again (docs/RELEASING.md, The bump commit).

## Document links (2.1.0-beta.2)

A PDF's own links (a planner's tabs) live in `notebooks/<id>/doclinks.ini`, never in links.ini: own caps (16,000
links, 1.5 MiB, 1,024 a page), so the user's 4,000/512 KiB/64 and a 2.0 build's reading are untouched. `doclinks.rs`
holds the file (24-byte records sorted by page, annotation order kept), `pdflinks.rs` takes records from any
source (KOReader's `links.txt`, and the PDF import's link annotations) and validates, seeds (a hash of page and annotation index), fills (same
target and area within 2 px is one link) and trims to a water level at 90% of links and bytes, the densest pages
first. The editor keeps them in `EditorState.dl`, read at open; taps try the user's links, then a document link
whose exact area holds the point, then one reached only through the 7 mm growth (`doclinks_at`, later annotation
wins a tie); the eye draws `LinkBoxes.doc` dotted and unnumbered; the Links bar folds them into one row (before any Linked from rows) whose
chips (`LinkBar.docs`, grouped by target, a vector since a month page has 365) open in the bar itself, with X
going back; their card (`linkcard_set_doc`) is read only and offers Rename the page. A finger hold on one arms
Select (D7b a): the hold asks `link_under`, which never sees them. Nothing that builds the Graph or the library
index reads the file; Clear page, the lasso, the clipboard and the 64/4,000 checks read `nav.links` alone, so they
never see them by construction. Copy page and Copy to notebook carry them (the latter only to targets that were
copied too); the notebook PDF and raw zips carry them.

## Web links as a QR card (2.2, issue #174)

A PDF's web links (link annotations whose action is a URI) were counted and left out. From 2.2 an address that
passes the rules is kept, and a finger's tap on its area shows a card with the address and its QR code, for a phone
at arm's length to open. The Kindle never opens, fetches or runs an address: the card draws the stored text and a
code made from it, and nothing else.

- **Where they live: `notebooks/<id>/weblinks.ini`** (`weblinks.rs`, FORMAT.md "Web links"), a file of its own,
  one `web.<page id>=<seed>,<x>,<y>,<w>,<h>,<address>` line a link. Not a new target kind in `doclinks.ini`: 2.1.0
  reads `doclinks.ini` and carries the lines it does not know only up to 16 KiB together, past which it refuses the
  whole file (no tabs at all there). A planner or a book with a few hundred web links would have cost a 2.1.0 user
  every tab. In a file of their own the web links are simply absent in 2.1.0 and before, which never open it and
  never write over it; `doclinks.ini` is the same bytes as for the PDF without its web links.
- **The rules** (`weblinks_address_ok`, `weblinks_authority`): `http://` or `https://` (the scheme in either
  case), printable ASCII other than a space and `\` (0x21 to 0x7E), at most `WEBLINK_ADDRESS_MAX` (200) bytes, under
  the 213 bytes a version 10 code holds at level M, the largest `qr.rs` draws, so every address kept has its code,
  and a plain host: `<host>` or `<host>:<port>`, no `user@` part, a host of letters, digits, `-`, `_` and `.`, a
  numeric one only as four plain numbers, a port without a leading zero. What is refused is each form whose host a
  browser reads otherwise than its text says (`\` as `/`, the text before an `@` as a user, `%2E` as a dot,
  `0x7f.1` as `127.0.0.1`), so the card's title (`weblinks_host`) is always the host a phone opens, as the URL
  standard writes it (`URL.host`: lower case, the port unless it is the scheme's own); a unit test holds the title
  against a browser parser's answers. The worker
  trims the PDF string's ends (spaces, line breaks, NULs: `weblinks_address_from`) and checks; the writer checks the
  `W` record again (`parse_record`, `Collected::take`), and the reader checks the file's line again. A refused
  address stays a counted web link left out (`LeftOut.uri`).
- **The worker** (`pdfwork.rs`, `Walk::target`): a URI action's string is read and, when the rules take it, each
  quad (or the Rect) of the annotation goes out as `W <src> <x> <y> <w> <h> <i> <address>`, the area as an `L`
  record's (its box; no polygon), `i` its place among the page's web links. The page links never lose room to
  them: the walk sends every page's `L` and `Q` records first, exactly as for the PDF without its web links, and
  keeps the web links for a second pass after them, at most `WEBLINKS_PER_PAGE` (256) a page and `WEBLINKS_MAX`
  (4,000) in all, what a notebook keeps, under what is left of `LINKS_MAX` and the walk's 3 MiB of records; those
  left out are counted (`U <capped> <off> <long>`) and added to the end's "Some links were left out.". A web link
  with nothing of it on the page is left out by the walk (it would take a page's room there) and counted as off the
  page; an http or https address over 200 bytes is a refused one (`LeftOut.uri`) counted apart too, and the import's
  log line of web links says both. So `doclinks.ini` and
  `nav.ini` are, for any PDF, what the PDF without its web links gives. The first slice keeps the `W` records in `webs.part`, a part of their own
  (`WEBS_PART`, only for a PDF with a web link), never in `links.part`, which 2.1.0 reads: an import 2.2 began and
  2.1.0 finishes keeps its tabs and names, without its web links.
- **The writer** (`pdfimport.rs`, `put_weblinks`): the last slice of a new notebook writes `weblinks.ini` in the
  work folder when there is a web link (`weblinks_fill`: validated, one of each, the same address with its area
  within 2 px; 256 a page; then `weblinks_water`, 90% of `WEBLINKS_MAX`, 4,000, the densest pages first); a fill's
  commit (`fill_weblinks`) adds the web links of the pages it adds only, the notebook's own never trimmed. Those left
  for room count in the end's "Some links were left out.".
- **The editor**: `EditorState.wl`, read at open and pruned as `dl` is. What a finger's tap opens where links
  meet (`link_follow`): the user's own links first, their touch area grown to a finger's 7 mm too; then the
  document's page links (a planner's tabs), a small tab's grown finger margin too; then a web link (`weblinks_at`:
  exact area first, then the 7 mm growth). Grimoire's own links to pages win over a web link's area wherever they
  reach, so a whole-page web link never hides a tab. The clock's corner is the clock's over a web link, as over a
  user's link (`editor_control_at`; a tab under the corner still takes the tap). The tap
  opens the long-press card in a form of its own (`linkcard_set_web`, `LinkCard.web`): the heavy border around the
  link's exact box, the card beside it (the popout's place), the host as its title (`weblinks_host`, in Terminess
  bold; a host too long for the card shows "..." and its end, where its own name is), the address as stored and
  always whole (in Terminess, the face of every look, broken between its characters: any 200 printable bytes take at
  most 5 lines; in a look's own face 200 wide letters took up to 9), "Scan with a phone's camera",
  the code in a 600 px box (a symbol of 37 to 65 modules: 9 to 16 px, 0.8 to 1.4 mm a module on the Scribe; its
  negative under Invert, as the Share screen's) and Done; a tap outside closes it too. A finger held on a web link
  arms Select, as on a document link. The eye draws their boxes with the document links' (`LinkBoxes.doc`). Copy
  page and Copy to notebook carry them (to any notebook: a web link goes nowhere inside it); when they cannot, the
  document links' toasts say so. Raw zips carry `raw/weblinks.ini`.
- **Where they never appear**: the Links bar, the backlinks cache, the library index and the Graph (a web link
  points at no page), the Index and Find (they list pages and names), the notebook's PDF (a choice for the owner:
  BACKLOG.md), the lasso, Select, Clear page and the clipboard. Nor in a PDF used as a template (PDFs as
  templates): the template job asks the worker for the page count and the pages only (`PROBE`, `R`), never `LINKS`,
  the one command whose answer holds `W` records, so a template PDF's web links are never read; a template is drawn
  under a page as a picture template is, with no link of either kind.
- **Tests**: `weblinks.rs`'s unit tests and `tests/test_weblinks.rs` (the file, the caps, carried lines, what
  2.1.0's readers see and write, Copy page and Copy to notebook, raw zips); `test_pdflinks_import.rs` (the rules
  through a real worker, the `W` record, an import's other files byte for byte those of the PDF without web links,
  a page past 256); `test_pdf_fill.rs` (a fill, a fill into a notebook with no `weblinks.ini`, and a fill past the
  water level, which trims only the web links it adds); `test_qr.rs`
  (`ui_qr_matches`, every address's code); `test_linkcard.rs` (the whole address and the host's end in every look
  the l10n check runs); scenarios `z_weblinks_1_card`, `z_weblinks_2_es`, `z_weblinks_3_fill`,
  `z_weblinks_4_wide` (the longest address of wide letters in Literata), `z_weblinks_5_overlap` (what wins where a
  web link meets a tab, a link of the user's and the clock's corner) and `z_weblinks_6_hold` (the card under
  Invert, a hold arming Select, a deleted page's web links dropped at the next open), whose
  `editor.link_card.qr` checks the code on the screen module for module against the address's.

## The notebook PDF, incremental and streamed (2.1.0-beta.2, lane L9)

Closing a changed notebook used to draw every page again (minutes for a 400-page planner, holding the one
background queue) and built the whole PDF in one buffer before writing it. Now `export_notebook_pdf_to` writes the
PDF to any `Sink` (a Buf, a file, a count, a connection) as its objects are made: a scratch buffer holds one page's
objects, a page's image goes to the sink straight, the xref's offsets are kept (8 bytes an object). The stream is
made by `zpieces.rs`: the bytes of stb's `stbi_zlib_compress`, gathered in pieces of 256 KiB that are never
grown, where stb's one doubling block ended at 24 MiB for a colour page of 13.9 MB that hardly compresses (and
was held twice wherever the allocator moved it to grow it: issue 79). Each page's
Flate stream is cached in `grimoire/.cache/pdf/<id>/` under a stamp (`pdfcache.rs`; the record's layout is in
FORMAT.md): a record that does not read or whose stamp is not the page's today is drawn again, and a page drawn
while its picture was missing or did not decode is never kept, so the cache can only make a PDF faster, never
different (tests hold the streamed bytes equal to a render with the cache off, count the pages drawn, and make a
page's picture only after a mirror drew the page without it). The stamp has the page file's identity, the
notebook's page size and paper, the dpi, the version and the renderer's fingerprint (its ink and its papers); the record has the
picture file's channels, size and time, taken before any page on it is drawn; a picture job's end takes the
notebook's records away (as it makes the page previews again). Links are not cached: the page is read for them
only when the notebook has a link on it (the user's, or a document link), since they depend on `nav.ini` and
`doclinks.ini`, not on the page's pixels. Only background jobs write records and prune them (256 MB in all;
deleted pages and notebooks; then whole notebooks by last use, the one in hand last; a notebook alone over the
cap keeps its first pages' records and writes no more); the share server's children read. Any job's process
prunes once a day too, so the cache follows deleted notebooks with the mirror off.

A page whose picture is colour (an imported PDF's page with colour, a colour template) is embedded as DeviceRGB:
`bgimage_render_color` decodes the picture once, before the page's canvases, and puts its luma in the picture
cache for the gray page under the ink (so the picture is not decoded twice); the ink drawn over it is applied as
a change of the gray paper beneath (`ink_over_colour`). A copy of the RGB picture is kept for the next page only
when the next page is on the same picture (`store_page_paper`, the page file's first bytes); otherwise the page's
luma goes from the picture cache at once. The gray canvas goes before the compressor, and the compressed stream is
handed to the sink as the compressor made it (no copy). Measured at the Scribe's page size (1860 x 2480,
`rust/tests/test_pdf_colour_memory.rs`): 27 MiB for flat colour pages and 51 for near-incompressible photo-like
ones on pictures of their own, 40 and 69 when pages share one picture (0c26d912: 53 and 81, 40 and 72).

The share server's PDF and zip answers are made into a spool file in the child and sent from it (so the answer has
its Content-Length and the progress counts stay exact), or made twice (count, then send, held to the count) with no
room for a spool; a zip's PDF entry is written with a data descriptor, and a zip whose entry fails or passes what
32 bits can say fails whole. A mirror holds its notebook's lock (`.cache/pdf/<id>.lock`) for the whole job and
writes its own `<name>.pdf.<pid>.tmp`, renamed when whole, the folder synced; each mirror sweeps the temporary
files of mirrors that are gone.

Every background child carries two caps (`childcaps.rs`): `oom_score_adj` 500 (the PDF worker's 1000 is lane L5's;
the UI's is unchanged) and `RLIMIT_AS` at the child's size at fork plus a margin by kind (a streaming mirror 128 MiB,
from the colour page measured above with about 60 MiB of headroom; previews and map layouts 128; the font check's
writer 128, two copies of a 24 MB font; a file's preview 128, a picture or a font read whole; a file copy 64;
compaction and the default 256; a picture job 512, above its own tighter cap), applied after `child_setup` for each bgjob child, the detached child, the share server's render children
(128 MiB) and Live view's viewer children (64 MiB). A child that cannot read its own size (`/proc/self/statm`) is
capped at 1 GiB plus its margin, never left without one. Both caps are a Linux kernel's: a build with the
`linux-kernel` feature (PORTING.md) applies them too, except that a child there that cannot read its size gets no
address-space cap (an allocator there may hold more than 1 GiB from the start); the host build on macOS applies
nothing.
A Kindle notebook's import (`nbk.rs`, #467) keeps within its kind's 512 MiB by holding its `nbk` once: the
fingerprint records are taken out in the file's own buffer, the tables are walked for where each row lies (no copy
of a row is kept), each fragment is read, indexed and let go of, and a page's fragments are read again when that
page is written, one page at a time. A 98 MB notebook of 185 pages peaks at 1.28 times the file
(`rust/tests/test_nbk_memory.rs` bounds a made one at twice its size); read whole, with copies of its rows, every
fragment's values and every page's ink at once, it took 5.6 times: about 370 MB on the Kindle, where the kernel's
out-of-memory killer ended the import before it reached the margin (the child's oom_score_adj of 500 makes it the
process taken, not the app). A child that ends otherwise than done says why in bgjob's line: `bg: <kind> pid N
FAILED (signal S)`, `(exit E)`, or `(its end was not seen: <error>)`. An allocation the cap refuses aborts the child
(signal 6) and the out-of-memory killer's kill is signal 9: neither leaves a line of the child's own. The reader's
time is bounded the same way, whatever the file holds: a table's walk visits each page once and its rows claim no
more bytes than the file has, an Ion value nests at most 64 deep, a page's story walk has a budget of values looked
at, and all the pages together have one of eight times the file (64 MiB at least). Each fragment is decoded
against what decoding it costs (128 bytes a value, more than one takes in memory, and the bytes of what it copies),
at most 32 MiB over its own size and never more than its page or the notebook has left, and stops there: a value of
one byte in the file is never decoded whole before it is counted. A file past any of them is refused, with the
reason in grimoire.log.
A page's layout (#480) is drawn once for each page canvas it is on (`nbkpaper.rs`, with the vello_cpu rasterizer
hayro already brings) into an 8-bit picture of the page's size, 256 rows at a time, written to `bg/` and let go of
before the next page; page 1's is kept for its thumbnail, whose ink is drawn on it in place. The 98 MB notebook
still peaks at 1.28 times the file. A layout's reading is charged to the same budget as the pages, for what decoding
it costs (a reading that stops at its limit included), and a layout that does not read is not read again. A page's
canvas sides are 1 to 1,000,000 (the Scribe's own otherwise), and a layout squeezed onto the page to less than a
thousandth of a pixel a pixel is not drawn. Its drawing is bounded before anything is drawn: its shapes, its paths'
numbers (192,000), its box and how far its points reach, then what drawing it costs on the page, reckoned from its
paths: the length of its outline (both sides of each stroke, four pen widths for each cap of each dash and each open
end, the miter limit's widths, four at least, for each join), its dashes (8,192), the pieces its strokes expand to,
and the area its shapes cover (16 pages). What takes no flattening is reckoned and checked first, and the
flattening that counts a shape's lines stops once it has more than a shape may. The busiest of the Scribe's own
layouts uses an eighth of each. Each stroke is then expanded once
(its path flattened first, so that what the stroker makes is what was reckoned) and every outline is flattened to
lines and counted as it is made: at most 262,144 lines in a drawing and 30,000 in one fill, which keeps the
winding of any fill within the rasterizer's 16-bit count. A band of rows fills only the shapes that reach it. All of
a notebook's drawings take their cost from one budget of four drawings at the bounds, and an import makes at most 16
drawings. The worst drawings within the bounds hold under 30 MB over their picture and take a fraction of a second
each. What the painter holds is allocated fallibly; what the rasterizer and stroker allocate inside a call is held
by these bounds alone. A layout past a bound is not drawn and leaves its pages blank: the notebook still imports.
Lines that lean less than 1/64 pixel from upright are drawn upright: the rasterizer can lose such a line's winding
for a row of tiles when it runs within rounding of a tile's side.
The CI job `sandbox` mirrors a Scribe-sized colour page under the real cap. The mirror logs its pages, how many it
drew, its time and `VmHWM` ("bg: export of ...: N pages, D drawn, T ms, VmHWM K kB").

## Fast navigation and optional KOReader integration (1.1.0-beta.2)

The Pages screen (`pagesview.c`) draws a fixed screenful of numbered tiles, never `load_page` or
`page_render` for a preview. There is no preview cache. Selection is still by page index; a number
pad (keyboard page 2) validates a direct jump before the selected page is read. New page inserts
after the open page or the last selected page, using the notebook's paper. Copy page duplicates
the one selected page after itself, with a new page id and the original bytes. Image-paper copies
share their picture. Both keep the first page in place. A failed notebook-list save rolls the
insertion back and removes the new file. Book-page labels come from `source.ini`; a copy is a note
page and does not get the original's book-page mapping. Since 2.0.0-beta.2 a held page's card and the
bottom row (with pages ticked) also have Move to... and Copy to notebook.... Move to... reuses the number
pad (`PagesView.moving`): the number typed is the page the ticked pages go before, one past the last (or
an empty pad) the end; `store_move_pages` rewrites only `notebook.ini`'s order, and the editor follows the
open page by id. A move is one undo step of the notebook's own, not the page history's (history stays per page,
so the editor's Undo button never undoes a move): `store_move_pages_undo` gives a `PageMoveUndo` (the order
before and after), kept in `PagesView.move_undo` and dropped as the notebook closes. While it applies (the
same notebook, its pages still in the order the move left: an add, delete, copy or another move changes
that; a rename does not) and nothing is ticked, the bottom row's Undo stands in Move to...'s place, and
`store_undo_move_pages` writes the order back through the same `reorder_pages` path (notebook.ini only).
A tile held `DRAG_HOLD_MS` (300 ms, half of `HOLD_MS`, by the contact's own clock), moved past the slop and then off the tile
is dragged (`PageDrag`) with no card drawn: the card waits for `HOLD_MS` (600 ms) held still, and a drag
from a card already up starts at the slop and takes the card down in the bar's first refresh (the owner,
2026-11-04: the card popped and taken down again before every drag was "too disruptive as a pair"). Between
the slop and the tile's edge the contact is `drag_armed` and nothing is drawn: a slow tap rolls past the 30 px
slop too, and lifted on its tile it is the tap it was (`press_is_tap`), which matters most on a ticked tile,
whose own gap would gather the ticked pages. A contact that passed the slop before `DRAG_HOLD_MS` is never
armed, so never a drag (a flick, or nothing). The view as drawn is kept,
and a bar in the gap alone (`drop_at`: the half of the tile under the contact says before or after it; past
the last tile, the end; no outline of the tile, the owner's ruling of 2026-11-03) is drawn over it inside the
grid's band and refreshed fast, only where it was and is; 700 ms over the top bar or the bottom row
turns the screen (the band alone refreshed). The lift asks `store_move_order` whether the gap changes the
order: then the carried pages (`PagesView.carry`, the ticks left as they are) take Move to...'s path (one
undo step, one Full redraw);
else no undo step: a lift in place or over the bars takes the bar off (copied back from the kept view, one
fast refresh of its rect, or nothing when it was off the grid already), and a cancel draws the view again
(one Ui redraw). Copy to
notebook... opens `NotebookPicker::start_copy` over the Pages view, without the open notebook; a page tile
there (the copies go before it) or At the end gives `NotebookPick::Place`. `store_copy_pages_to` copies the
files (docs/FORMAT.md, Moving and copying pages), then `nav_copy_pages_across` the names and links, every
target through `nav_target_across`, the one rule for a link crossing notebooks (lasso paste shares it).
The destination's compaction stops first (`bg_cancel_notebook`), as when a notebook opens; its card is
drawn again when the copies come first, its PDF mirror is queued, and so is its compaction when a copy
holds erase strokes. The browser reader similarly
uses one image at a time and a GET page field at the top (`?p=N`), clamped to the notebook's range.

`src/koreader.c` discovers the hosted directory or three common installations and manages the
plugin and optional patches. Different patch contents at a managed filename are preserved.
Terminess fonts are copied from the binary's embedded font data. The Rust tree alone keeps them the
binary's (`koreader_fonts_refresh` in rust/src/koreader.rs, rust/PORTING.md's Rust only): at each
start it writes again the copy in KOReader's `fonts/Grimoire` that differs, where it is there or the
Terminess patch is applied (docs/KINDLE.md). Right after it, `koreader_patch_refresh` (Rust only too)
replaces a Terminess patch in KOReader that is byte for byte an earlier Grimoire copy
(`app/koreader/legacy`) with the current one. No KOReader settings Lua is
executed. The plugin's custom wallpaper export is a bounded PNG committed by write-then-rename,
read by `store_load_koreader_sleep`; it is cached only when used and freed at shutdown.

The handover wrapper retains KOReader's frameworkStarted LIPC service across Device:exit when
its native framework was stopped. Input/screen teardown still occurs before Grimoire. The handle
closes after Grimoire returns, before koreader.sh starts a new reader process. App exit statuses
propagate to the plugin so failed launches keep the diagnostic marker.

## Page previews: the Pages view and the page pickers (2.0.0-beta.2)

The Pages view's tiles and the destination picker's (Copy to notebook..., Link to...'s other notebooks)
show the small previews of `.page-previews/` (docs/FORMAT.md), which the UI only decodes. A screenful's
missing previews are asked for before its tiles are drawn (`bg_request_page_previews_but`), as one batch
for the background job (bgjob.rs, `store_build_page_previews`), which draws them in a forked child, so
the UI never draws a page for a tile.

- **Each tile as its preview lands.** The job makes the batch's missing previews cheapest first (pages
  with a current kept drawing, then by the size of their files: a dense page last) and tells an open view
  of each one as it is written (the `updated` token). While a batch of the notebook shown is being made the
  editor looks every 100 ms (`PREVIEWS_POLL_MS`, else every 500 ms) and draws only the tiles that show
  something else now (`PreviewCache::changed`, against what each tile was drawn showing), in one GL16 of
  them: never the whole screen, never a flash, never twice for the same preview. Previews that land within
  one look come in one refresh.
- **A tile still waiting shows an hourglass** (`ui_tile_loading`, the md-timer_sand glyph, black, a third of
  the tile), drawn once with the tile and left until the preview is drawn in its place. A tile whose batch
  ended without its preview (a page that does not read, one from a newer Grimoire) shows its number alone,
  as every tile did before; it is asked for again when the view opens again.
- **A batch asked for while another runs** (the view turned to another screen while a dense page is drawn)
  is queued, put before the other queued previews of that notebook (`bg_prefer`), and the batches of screens
  turned away from that still wait in the queue are dropped (asked for again when they show). With three
  cores or more (`std::thread::available_parallelism`), a batch a view waits on starts at once in a second
  child beside the first (bgjob.rs `extra_slot`: one such child at most, previews only; each child holds a
  page canvas and a page at a time).
- **Never two children on the same pages** (bgjob.rs `next_job`): a previews batch does not start while the
  other child runs one of the same notebook over any of the same page indexes (the same batch, or one that
  meets it, as the 24 tiles of Choose from the pages... meet the warm-up's 9); it waits for that one, then
  finds its pages made. The same batch queued already (the idle warm-up's, a view's from before) is the one a view waits on:
  it reads the notebook's page list as it starts. One already running that the view did not ask for read the
  list before, and the pages may have moved since (a page deleted, pages added), so the view queues its own,
  which runs after it and makes only what it did not. A second child that cannot be forked (the memory short)
  puts its batch back at the head of the queue, for the first child, and none is tried again until the first
  is free. When the last batch of the notebook shown is gone, ended or dropped unstarted, the tiles still
  waiting are drawn again (their numbers), so no hourglass stays.
- **The open page's tile** is made from its canvas as the view opens (it is drawn already), kept while the
  view is open (`retain_screen`), and left out of the job's batch, so a dense open page is never drawn twice.
  It is left out as well when its preview is current, as the idle warm-up leaves it out: the two then ask for
  the same batch. Its preview on disk is written by the idle save, or by the job once another page is open.
- **Dense pages.** A page with a current kept drawing (`p<id>.full`) gets its preview from that drawing,
  read back, not drawn; a dense page the job draws keeps its drawing too (`store_page_dense`: a page file of
  512 KB or more, the test "Loading page..." below went by too until the owner's decision of 2026-11-04;
  `store_save_page_render_at`, only while the page file is still the one it read), so the page then opens
  quickly in the editor as well. No other page keeps one from the job, however long it took to draw, not
  even a slow page under 512 KB that says "Loading page..." (the owner's ruling: ordinary pages save nothing
  extra; the editor still keeps the drawing of a page it took a second or more to draw, as it did before
  2.0.0-beta.2). A kept drawing does not make a page dense: counted, every page the editor kept, or an
  earlier build's job, would keep a drawing from the job for good. A stale kept drawing is never used, nor
  counted as a quick page when the batch is sorted (only one whose whole stamp is current: the page file, the
  size and the renderer's fingerprint). A page drawn with its picture paper white (its picture missing or
  unreadable in the child) keeps no drawing and gets no preview, as in the editor: its tile shows its number,
  and the next view that opens asks for it again.
- **Opening a slow page** (a page turn, a jump, a notebook opening on it, the page left after a deletion)
  that has no current kept drawing (`store_page_slow`: a page file of 256 KB or more, so every dense page
  too) says "Loading page..." (`render_page_open`): the toast is put on the panel (app_flush) before the
  drawing starts, and taken down once the page is drawn. Never for a page that draws quickly, nor while a pen
  held on an action holds the panel. It went by `store_page_dense` (512 KB), the job's rule, until the owner's
  decision of 2026-11-04: a page of handwriting is under 0.3 MB and draws in well under a second, but one of
  about 0.3 to 0.5 MB could sit 2 to 4 s on its first open with nothing said, so the notice now starts at
  256 KB and kept drawings stay at 512 KB. A page between the two keeps no drawing from the job; the editor
  keeps its drawing once it has taken a second or more to draw (on a Kindle, most such pages), so then only
  its first open, or one after a change, says so.
- **The log.** One line per batch, from the job: `previews: nb=ID pages=N cached=N kept=N drawn=N keep=N
  ms=N first=N slow=pID:N cores=N` (pages in the batch, previews already made, kept drawings read back,
  pages drawn, drawings kept, the batch's time, the first preview's time, the slowest page, the processor's
  cores), beside bgjob's `bg: page previews of ID (pid N)` and `done` lines (`beside pid N` for the second
  child).

Drawing previews straight at their size (the page's strokes scaled to 300 x 400) was measured and not
adopted: about 8 times faster on a dense page, but not the same picture (thin strokes and hatching come out
darker or lighter: a mean difference of 13 to 81 gray levels on the owner's dense pages, against the shrink
of the full drawing; drawn at twice the size and then shrunk, still 3 to 9 levels and up to 6% of the pixels
more than 32 levels apart).

## Touch gestures, the Links bar, Find and the link areas (2.0.0-beta.5, the Rust build)

**Touch.** Fingers reach the editor through `touchgest.rs`, a pure recognizer that input_evdev.rs
(the Kindle) and sim_sdl.rs (the runner) each feed contact frames and the pen's state, with kernel
time (`wrapping_sub`, never `now_ms()` inside a batch). It keeps the one-finger tap/link-hold
stream and recognizes ZOOM, PAN, SWIPE and TAP. Phase 3 selects provisional `TG_TUNE`:
a 16 mm swipe within 1200 ms and a tap within 400 ms, with the other gates in
[TOUCH-STUDY.md](index-hook/TOUCH-STUDY.md). `TG_TUNE_V1` retains the older behavior for replay.
Three-finger patterns require at least three reported slots; two-slot panels suppress them.
Pen contact wins; nearby hover, resting palms and held contacts suppress actions. A fresh
hover far from all fingers can permit a swipe, and pinch can start immediately after writing.
One finger is held as the writing hand only on the notebook's ink (the page with nothing over it,
off the panel and the link strip), by the same near and far rules; on the Library, a sheet, a
keyboard or the panel a finger always counts. On a keyboard's keys a second finger landing before
the first lifts is the next key (roll-over), never a two-finger session.
A swipe refused only for the pen says so once in ten minutes. The editor tells
touchgest what its screen allows (`touch_context`: whether the page pans, zooms, may start a gesture)
after every event, so a sheet, the bar or a keyboard makes a drag a swipe, which the mirror rule closes
the menu with. What a gesture does is `gesturemap.rs`'s (the built-ins, then `gestures.ini`), through
the same `editor_shortcut_at` a key uses; a page turned left by a gesture on the last page adds a page as the next-page key does, unless `gesture_new_page` is off (then it stays on the last page, with no toast). The corner's
clock tap (status.rs) decides at the lift and every finger tap that phase adds checks it first.
`grimoire.log` has one line per touch session and the owner's opt-in `touch-trace.txt` has every
contact frame (docs/FORMAT.md, docs/KINDLE.md).

**Sideways.** With `landscape_fit` (on by default) a page turned sideways rests whole, at the height of
the screen (`view_rest`): nothing scrolls, so two-finger swipes work anywhere, and a pinch zooms in from
there. Off, the width fills the screen as upright and a vertical two-finger drag pans.

**The Links bar** (linkbar.rs, hosted by the editor as dispmenu.rs is) is a card along the bottom with one
chip per place the open page's links go (the Index, a named page, a numbered page or a page that is
gone), in reading order and counted when two links share a page, with no number (the page's link
areas have none); a tool row has Name page, Go to page (the Find sheet) and Areas. It opens and closes on one Ui refresh of its card (no flash). Tapping a chip
peeks: the page above the bar is that page, drawn from a small canvas cache (the origin's own canvas
is never touched, so nothing autosaves, undoes or follows a link on the peeked page), and the view
is never saved. Staying (a finger tap on the page, a pen down outside, the chip again) commits it: the
origin goes on the back list, the cached canvas is swapped in (no second read or render) and one Full
refresh clears the peeks' ghosting. Cancel (X, two fingers down, Close menu, the Links button) puts
the page back as it was left, zoom and all. The bar and Find draw over the panel, and a press on
either is a DU of its own (`app_press_feedback`).

**Find** (findsheet.rs) is the Pages view's number pad done again for the whole notebook: a split
keyboard host puts the rows card above the keyboard, a number offers "Go to page N", letters search the
Index's names (accents and capitals ignored; names that begin with them first, then a word, then
anywhere inside). A result goes through `go_to_page` and one Full.

**The eye** (`link_areas`) draws a dotted box (canvas_dash_rect) and a numbered tag over each link's box
(from 2.0.0-beta.6 its area, or its ink for a link that has none) at compose time. It is never drawn into `page_canvas`, so it is never in a thumbnail, a PDF, a share
page or the sleep screen. The tags carry the bar's entry numbers, from the same grouping function.

**Refresh choices.** DU is 188 ms (294 cold), GL16 271 ms and GC16 341 ms. Screens only `app_invalidate`
and `app_flush` presents once per loop pass with the strongest mode over one union; nothing here adds a
display call or a wait.

| Surface | Waveform | Rect |
|---|---|---|
| Two-finger gesture while moving | none: the action's own refresh is the feedback | |
| Pan or zoom | Fast at most every 180 ms of the event clock, then Ui at the end if it moved | whole screen |
| Panel press cancelled by a second finger | Fast | the button |
| A bar chip or button press | DU at once (`app_press_feedback`), outside the accumulator | the chip |
| Bar open or close | Ui | the card |
| Peek | Ui, one present | the page area united with the card |
| Commit | Full (resets the every-30th counter) | whole screen |
| Cancel | Ui, or Full after three or more peeks | whole screen |
| Back chip, pager | Ui | the page area, the chip grid |
| Eye toggle | Ui of the button, a flush, then Ui of the boxes' union | the button, then the union |
| Find open from the bar or a key | Ui | rows card and keyboard |
| Find open from the Pages view | Full (the view closes in the same refresh) | whole screen |
| Find typing | Fast field, rows and key, each flushed; one Ui of keyboard and rows 900 ms after a pause | |
| Find result | Full (`go_to_page`) | whole screen |
| A gesture's page turn past either end of the notebook | none: the page stays, with no toast (2.0.0-beta.2) | |
| `landscape_fit` toggled sideways | Full | whole screen |

No GL16 and no toast ever run while the pen is down for ink: a pen down during a peek commits it at the
PenDown, and the stroke is swallowed (`draw_begin` never runs, so pen mode is never on for it). The
every-30th-Ui promotion to Full stays.


### Back and Forward (fork, 2026-12-13)

`navhistory.rs` keeps one reading history of places (notebook, page, view) with a cursor, saved to
`root/nav-history.ini` and capped at 50 places. Every jump (a link, Find, the Pages view, opening a
notebook from the Library or Graph, or start-up on a different place) records a place, while
ordinary page turns only update the current place's page and view; a new jump after Go back drops
the places ahead (the browser rule). Go back and Go forward (`go-forward`) move the cursor and
reopen the place with its view, skipping and dropping deleted pages or notebooks; Back with nothing
before returns to the Graph when the notebook was opened from it. The Links bar's "Back to …" and
"Forward to …" chips read from the same history. Upstream's `back` and `notebook_back` lists are
still maintained for merge ease, but Go back no longer reads them.

### Snip (fork, phase C)

Design: docs/superpowers/specs/2026-12-13-snip-tool-phase-c-design.md. A snip is a box dragged over the open page,
saved as a picture, kept in a tray, optionally pinned as a card over the page while writing, with a way back to where
it came from.

- **Snip mode** (action `snip`, 201): a hold on Select in the tool picker, or on the panel's tool button while it
  shows Select, arms it (a hold on the button while it shows Snip goes back to Select). A pen or finger drag draws
  the dashed box (held to the page on screen, below the status strip); the lift shows a Save / Pin / Cancel bar. A
  drag under 3 mm either way is a tap and does nothing. Back, a turn, another sheet or a page change drop the mode.
  The mode never writes a notebook or page file and makes no undo step.
- **Capture** draws the page alone (the page canvas at 1:1, else `blit_view` into a scratch canvas), never a crop of
  `a.screen`, so the panel, status bar, link outlines, badges and the dashes stay out. The PNG is encoded and written
  in `editor_tick` with no contact down (`SnipMode::Saving`), never in a pointer handler; "Saving snip…" shows only
  over 1,000,000 px. The file is `root/snips/Snip N.png` (docs/FORMAT.md Snips); a name is its file's, as a
  sticker's is, so the tray's Rename and Files' Rename are one act. At most 500 snips.
- **The Snips tray** (action `snips`, 202, and the tool picker's Snips button, hit `P_PICK_SNIPS` 201) is
  `stickersheet.rs`'s structure over `snips/`: tiles newest first, Edit (Rename, Delete to the trash), and a viewer
  with Pin, Go to source and Close.
- **The pinned card** (`snipcard.rs`): one snip at a time, a full-width band docked to the top or the bottom of the
  page area, at most 40% of its height, with a header (name, Source, Top / Bottom, close). The band takes no ink: a
  pen stroke that starts in it makes none, one that runs into it ends at its last sample outside it, and a finger
  pan or pinch begun on the page still works (one clip rect for live ink, `LiveStyle.clip`). The pin is
  `root/snip-pinned.txt`, read back at the next start; a pinned file gone, renamed or trashed drops the pin silently.
- **Go to source** (the viewer's and the card's Source) opens the snip's notebook and page the way a followed link
  does, so Back returns (the reading history), and the page opens fitted like any page. A source gone says so and
  moves nothing. The card stays; when it would cover the snipped area (the top of a page, the card on top) it moves
  to the other side. `editor.snip.source_rect` reads where the area is on screen.
- **Place** (phase B; the viewer's fourth button, hit `SN_HIT_VIEW_PLACE` 13, `SnResult::Place`;
  `editor/snip/place.rs`): `SnipMode::Placing` puts the snip over the open page at the size it had on its source page
  (its capture zoom undone, held to the page), in the middle of the page area the screen shows (clear of the card),
  with a Smaller / Larger / Place / Cancel bar under it (`B_SMALLER` 4, `B_LARGER` 5, `B_PLACE` 6). A contact on the
  page (not the bar or the panel) moves it: its outline follows with fast refreshes and its pixels are left out until
  the lift, then drawn again with one refresh. Smaller and Larger step by 1.25 about its middle, from a 3 mm side to
  the page. Place draws the page's paper alone at the page's size, the snip over it (`canvas_blit_fit`), keeps that
  as a picture of the notebook of the template role (as Ask's answer pages, so Ask and Digest's book text and Zotero
  ink's page map never count it) and puts the page onto it with `apply_paper` (Undo and Redo as for a photo; a
  read-only page is refused as always); the strokes stay strokes, over it. `snip-papers.txt` (docs/FORMAT.md Snips)
  lists the pictures, and `store_new_page_paper` (a `// fork: Snip` hook in `store.rs`, beside Ask's) gives a page
  added after a placed page the notebook's paper. A Zotero PDF's pages and pages on a document's picture are refused
  (their paper is the document's page: the Zotero highlights and sync are keyed by it); a placed page takes another
  snip, over the first. A contact moves the snip only past the tap slop; the panel, the pinned card and the widgets
  stay drawn over it (and their buttons work: a contact on a widget is the widget's in every Snip mode); after a pinch or scroll the bar goes under the snip again. A page whose picture is
  gone (no job making it) says so instead of "not ready". Cancel, Back, another page or notebook, a sheet or a turn
  leaves the page as it was. A picture under a colour template is kept gray. Probes: `editor.snip.mode` `placing`,
  `editor.snip.place`, `editor.snip.paper`.
- **Pick-up** (a first slice of phase A): in Snip mode, a tap (a contact that never moves past the tap slop) on the last snip
  placed on the open page picks it up again (a straight line drawn onto it makes no box and picks nothing up): placing begins with it where it is, and Place puts it onto the paper it was first
  placed onto, so it moves rather than copies (Undo puts it back). The placed list's record of the picture says
  which paper, where and which file; only the last snip placed on a page can be picked up (earlier ones are in the
  paper under it), and the old picture stays on screen under the outline until Place. A snip file gone since says
  so.
- **Hooks in upstream files**, each line marked `// fork: Snip`: `editor.rs` (`mod snip`, `EditorState.snip`,
  `Owner::Snip` = 30, the tool button state `TB_SNIP` = -200 and the picker's Snips button `P_PICK_SNIPS` = 201, the
  pointer, back, shortcut, tick, compose, probe and point entry points, the card's relayout on open and turn, its no-ink
  checks in the draw and erase paths and its live-ink clip), `actions.rs` (`SHORTCUT_SNIP`, `SHORTCUT_SNIPS`),
  `shortcuts.rs` (`SHORTCUT_LAST`), `app.rs` (the `snips.*` probes), `fsview.rs` (`snips` one of Grimoire's own
  writable folders, so Files renames and trashes snips), `library.rs` (the Buttons and Gestures sheets' row counts, in
  its tests), `store.rs` (phase B: `store_new_page_paper` asks `snip_is_placed_paper`) and `lib.rs` (the three
  modules). The work is in `snip.rs`
  (storage), `snipsheet.rs`, `snipcard.rs` and `editor/snip.rs` (a child of `editor`, like `editor/ask.rs`, so it
  reaches the view state). English only for now (`tr()` / `c_()` with notes; other languages fall back).
- Tested by `tests/test_snip.rs` and the lib tests of the three modules, and headless by
  `tests/scenarios/zz_snip_1_capture.qs` (capture, not written to the page, picture equal to a fresh capture),
  `zz_snip_2_tray_pin.qs` (tray, viewer, pin, no ink under the card, Source in a notebook and across notebooks, the
  card moving aside) and `zz_snip_3_restart.qs` (the pin outlives the app).

### Clock corner after RC1 feedback

The status strip is retired: `status_reserved` always returns zero and the corner overlays the
unmodified page viewport. Defaults are on, small, top left. Loading legacy Bar settings migrates to
those defaults; legacy Off stays off. Display has no title-row mode button, and no Status display
assignment is advertised. `status-mode` remains a compatibility alias for the corner toggle.

## Links between notebooks: backlinks, anchors, broken links (2.0.0-beta.2)

What links INTO a notebook is spread over every other notebook's `links.ini`, so `backlinks.rs` keeps
it turned around in `root/backlinks.ini` (docs/FORMAT.md, Backlinks cache): a cache, rebuilt by stamps.
A save of `links.ini` (nav_save_links) updates its notebook in memory at once; opening a notebook asks
for a check of every notebook, which the editor's idle ticks do a few stamps at a time with at most one
`links.ini` read a tick (512 KiB at most), so the page is never held up; the file itself is read on the first
idle tick, never by a draw (a query sees what is in memory). Other notebooks' page names, for the Linked
from rows and the anchors, come from `backlinks_book`: their `notebook.ini` and `nav.ini` only (never their
`links.ini`), kept between builds for the 16 most recently used and read again only when one of the two
files changed. The Links bar lists Linked from
after the page's own entries (its own notebook's sources from the open Nav, always current, then the
cache's); a bar that is up is built again only when its rows changed. A Linked from row has no hold: a
long press on it is its tap. The Graph boxes other notebooks'
pages beside the plot (anchors), never as layout nodes, so the map keeps its shape and `graph.ini` its
`gen`. Each line is solid where that page links out to the box and dashed where it only has links in from
it, and an arrow at the box's start says which way its links go (two arrows: both ways); a page linked only from elsewhere stays hidden there (its box names it). A target whose page or
notebook was deleted (`nav_target_state`: a notebook folder that is not there is gone; one whose
`notebook.ini` does not read is only unavailable) is broken: dashed wherever it shows, and a tap opens
its link's card, which leads with what is gone. Following a link into another notebook pushes the
origin's page, view (zoom and offset, for its screen size) and back list; Back restores all three.

## Links without ink and the long-press card (2.0.0-beta.6, Index phase 2)

A link is (page, seed, target, area) in `links.ini` (docs/FORMAT.md). The area is screen-only: the eye
draws it at compose time and nothing puts it in `page_canvas`, so it is never in a thumbnail, a PDF, a
share page or the sleep screen. A link's box is its area, or for a beta.5 link with no area yet the box of
its ink; the smallest box under a finger wins. beta.5 links migrate at page load and on idle ticks (one
page per tick, read through `store_load_page_pumped`), and their ink stays as ordinary ink. Making,
deleting, retargeting and redrawing a link are undo steps (`ActKind::Link`, the editor applying the
records); a step whose save fails is dropped. Copy page copies the page's links.

**The strip.** Add a link (the bar's New link, the add-link action) shows a strip along the bottom
("Draw around what links.", a Cancel at its right). It is not a sheet: the page still pans, zooms,
turns and follows links while it is up (a page change cancels it silently). The next pen contact on the
page, whatever the tool, is the lasso.

**The lasso** (`Owner::Lasso`) is dashes drawn straight into the screen with `canvas_dash_poly`, one DU
per input batch, never pen mode or the live ink style: it is not ink, and touches neither the page, the
history nor the PDF. At the lift its box (page px) is the area; a box under 7 mm both ways says "Too
small" and the strip stays. A dotted rectangle (`canvas_dash_rect`) marks the area until the pick.

**Link to...** is a second `LinkBar` in pick mode (`EditorState.lt`): New page..., The Index, up to four
recent targets (this session's picks, then the back list), then the Index's entries, six chips a screen
upright, with a pager; a tool row of Search, Choose from the pages... (a new link only) and Cancel. It
docks at the top, below the clock corner, when the area's centre is in the lower 45% of the screen, and
at the bottom otherwise. New page... names a page added at the end and links to it (the open page
stays). Search is Find in PICK mode: its digits row reads "Link to page N", a row links instead of going
there, and its keyboard docks with Link to... (`keyboard_set_dock`). Choose from the pages... is the
Pages view picking, with no buttons beside its tabs and no Go to page.... The first link ever made toasts
a tip about tap and hold once (`hints` bit 1) instead of "Linked to ...".

**The card** (linkcard.rs). A finger held 600 ms on a link draws a heavy dotted border around its box
and opens a card beside it: Rename in the Index (Add page N to the Index... for an unnamed page),
Change where it goes..., Redraw the area and Delete link, Delete last; a read-only page's card has no
rows. The card goes right of the border, else left, below, above, never over the border, the panel
(when it can) or the clock corner. A Links bar row held 600 ms opens the same card above the bar for
every link of that row on the page: a ×N row has Rename, Change where they go... and Delete N links,
each one undo step for all N. Rename's keyboard docks away from the border; Rename keeps the card open,
every other row closes it. A tap outside closes the card and does nothing else. The Pages view's old
hold path (its picker, Remove link, The Index) is gone. Deleting a link never deletes ink.

**Refresh choices** (no new display call, no new wait):

| Surface | Waveform | Rect |
|---|---|---|
| Strip opens or closes | Ui | the strip |
| Lasso while drawing | Fast per input batch | each segment's box |
| Lasso too small | Ui at the lift, then the toast | the lasso's rect |
| Lasso lift | Ui, its own flush, then Link to...'s Ui | lasso, strip and rectangle; then Link to... |
| Link to... opens or closes, its pager | Ui | its card, the chip grid |
| A chip, row or button press | DU at once (`app_press_feedback`) | the chip or row |
| Find PICK typing | as Find: Fast field, rows and key, each flushed; one Ui after a pause | |
| Choose from the pages... and back | Full | whole screen |
| Pick done | Ui | the rectangle's band and Link to... (and the bar coming back) |
| Card opens from the page | four Fast strips of the border, each flushed on its own, then Ui | the strips, then the card |
| Card opens from a peeking bar | Ui of the page area with its borders, its own flush, then Ui | the page area, then card and chip |
| Card opens from the bar, not peeking | four Fast strips per box (at most three boxes), else one Ui of their bounds; then Ui | |
| Card closes | Ui | card and strips |
| Link undo or redo, Areas on | Ui | the records' boxes, before and after |
| Link undo or redo, Areas off | none: no toast (2.0.0-beta.2); one left up goes | its rect |
| Migration | nothing | |

The border's strips hold only black and white pixels and never meet, so DU shows them exactly; one union
of the four would be the whole box, and DU would posterize the gray ink inside it. No GL16 and no toast
while the pen is down: the lasso's GL16 comes at the lift.

The Index map is an editor-hosted full-screen menu. Its model reads notebook metadata and links,
without loading page files. The current page has two rings, selection a third; labels avoid both
other labels and other dots. Select/deselect refreshes the labels and incident edges as well as
the node and card, since a card-only update would leave stale bold edges and label knockouts.
Pan/pinch previews are throttled to180ms and settle on release. Layouts over300force nodes run
in a background child; a finished result is swapped in after500ms of idle time, fitted unless the
user has moved the view (then the dot under the plot's centre, or the selected one, stays put).

Only linked pages are in the map's model: every other page is hidden, takes no room in the
layout and no part in graph.ini's gen, so naming it or adding plain pages moves no dot. graph.ini
keeps the layout. On opening, kept dots stay put, a few new pages go beside their neighbours, and
a new link between far pages moves only its two ends and their neighbours (graph_relax_stressed);
a map that changed a lot (over 10% new pages, or too many stretched links) is laid out again from
where its dots were (graph_layout_warm), so it keeps its shape. The relaxation stops once the
map's shape settles, usually well before its 300 steps. The view button reads View: All (the whole
linked map) or View: Adjacent (the rings around a page), the view it shows now, and a press always
switches to the other one, fitted (2.0.0-beta.2: there is no "Fit:" label any more; the fit-page key
fits again). Only All and Adjacent are saved (graph.ini still writes
mode=around for Adjacent).

The Graph of all notebooks (2.4.0, issue #381; docs/beta2/GRAPH-ALL.md section 12) opens at most at 1x, and
in View: All arranges its groups for the screen, in the view only: each notebook's groups side by side in a card
under its one name, the cards in rows in the order the notebooks were made, as many a row as suit the plot's
shape, each group moved whole (graph-all.ini keeps the layout's places, and nothing is written). Each name is a
tag in the theme's button frame, placed after the selected and open pages' labels and before the others, over
its notebook's groups (or, for a notebook whose pages are all in other notebooks' groups, by its pages in one); a
tap on it fits the view to that notebook's pages, a second tap the whole map again. Page labels go right of
their dot when they can, never nearer another dot than their own nor over a dot's marks, and over a link line
only when no free spot is clear of one.

Nested Library folders are logical slash-separated paths stored in notebook metadata and
folders.ini. Notebook IDs and physical directories stay fixed. A subtree rename validates all
new paths and collisions before writing, retaining original metadata for rollback on write failure.

## Settings > Wi-Fi (2.1.0-beta.2)

Issue #40 (from #36: someone who relies on Live view among several networks): choose among the Kindle's
saved Wi-Fi networks from Settings, in the current Settings design. Nearby networks come first: opening the
sheet finds them (when the radio is on), with Rescan, Other... and Saved networks above the list. Each scan
row shows a three-bar signal icon, filled for the strength, and a small lock when the network is not open. A
saved row has a trash button at its right that deletes that profile at once. The connected row is filled black
with a white rule inside its edge; tapping it again disconnects, keeping the radio on. While Nearby is idle, a
quiet scan every 20 s updates the list in place: it never clears it or moves a name that is still there. Other...
types a hidden network's name, then asks whether it is Open, WPA/WPA2 with a masked password, WPA3-Personal with
a masked password, or WPA2/WPA3-Enterprise with a username and masked password. Enterprise add uses
PEAP/MSCHAPv2 through `wpa_cli` (credentials on stdin), with PMF optional and the SHA-256 AKM offered, so it
joins WPA2-Enterprise and WPA3-Enterprise (non-192-bit); the profile lives in the supplicant, not Saved
networks, and `save_config` is best effort. WPA3-Personal uses SAE through `wpa_cli`, with PMF required and its
passphrase on stdin. Both disable the supplicant's background scan, whose learned channel list can take the link
off-channel. WEP, OWE, WPA3-Enterprise 192-bit, EAP-TTLS and EAP-TLS stay out. No CA-certificate choice
ships yet, so PEAP does not validate the school's certificate.

- **Where.** A Wi-Fi row in Settings opens a full-page sheet drawn as its other submenus are. The status line
  and the radio control (Turn on Wi-Fi, Turn off Wi-Fi, or Retry) sit over the top buttons: Rescan, Other...
  and Saved networks. Nearby is the page it opens on; it scans once the radio is on, Rescan scans again, and an
  idle Nearby asks for a quiet scan every 20 s (WIFI_REFRESH_MS). Saved networks shows the Kindle's saved
  profiles, the one connected to first, eight a page with More, and
  each row's trash button. Tapping Saved networks again returns to Nearby. Esc goes back to Settings. The
  notebook's Settings has it too.
- **Rows.** A network's name is a name: drawn smaller or shortened as names are, never counted as cut short.
  Under it are what the sheet knows (Connected or Saved) and its security. The three signal bars fill from the
  scan's `signal` against `signal_max`; a saved network no scan has measured shows the bars unlit. The lock is
  over the icon's lower right for every security but Open, drawn from its shackle and body because the icon
  font's lock is not in every face. The connected network's row is filled black with a white rule inside its
  edge (its bars stay white); a tap on it calls the helper's disconnect.
- **Status.** "Connecting to <name>..." while a switch is under way, "Could not connect to <name>." after
  one failed, else the Share card's lines, with "Connected to <name>" when the name is known. A failed Add says
  "Could not add the network." (wifi_add_failed) rather than the generic read error, and a failed trash tap
  "Could not forget the network." (wifi_delete_failed); a later successful read clears either.
- **Add and delete.** A scan result that is not saved opens the masked keyboard for WPA/WPA2 or
  WPA3-Personal, or is added at once when Open; Other... takes a hidden name, then Open, WPA/WPA2, WPA3
  or WPA2/WPA3-Enterprise and its password. `wifi_add` derives the WPA/WPA2 PSK (PBKDF2-HMAC-SHA1 over
  the passphrase and the name) and sends its 64 hex digits on the helper's stdin, never in argv;
  WPA3-Personal sends the passphrase itself there (SAE needs it); the helper also takes a passphrase
  there for a direct call.
  A saved row's trash calls `wifi_delete` directly, with no Yes/No page; the helper tries wifid's
  `deleteProfile` property by name (older firmware), then by the profile's integer `netid` (from
  `profileData`, or `netidValue` when it is absent; the Scribe's wifid), then the supplicant's own
  network, and counts the profile gone only when a fresh read no longer
  lists it. Add and delete both read the networks back. Duplicate names are handled by wifid's own profile rules and the next read (no guessed merge in the
  app). A profile that is not among the saved networks afterwards did not stick: that is a failed add. The
  add's exits name the step in the log: 18 no valid PSK, 19 wifid refused the profile,
  20 no read came back after the change. The
  keyboard draws over the Wi-Fi page, which stays on the panel under it.
- **A switch** is wifi_join: the helper's `join <hex>` (ensureConnection), then a read of the network
  connected to every 2 s. It has worked once a read has the Kindle connected to that network (the helper's
  own report right after the request still names the old one: no false success), and failed when the
  helper refused it or after 45 s (JOIN_WAIT). Nothing switches back: the Kindle's service decides what it
  joins next. Turning the radio on or off forgets a switch; one switch runs at a time. A profile that took
  joins the same watch (the helper already asked wifid to connect): the sheet says it is connecting until a
  read names it, or names it failed.
- **Disconnect** is the helper's `disconnect`, called from a tap on the connected row. Wi-Fi stays on. It
  first puts wifid's connection manager in its manual `cmConnMode`, so it does not join the profile again
  the moment the link drops, then writes `cmDisconnect` with the current `cmProfile` (some firmware ignores
  it without that name), then without a name, then asks wpa_supplicant with `wpa_cli … disconnect` (with a
  two-second bound, and the known control-socket paths tried). Once the link is down it pins the drop with
  `wpa_cli disconnect` and disables that network at the supplicant, since the supplicant can reassociate on
  its own within a moment, and so can a bare reconnect from wifid. It waits for `cmState` to leave
  CONNECTED, looks once more a second later, and requires the report to say connected=0. A later join, add
  or turn-on asks wifid to connect, which manages its own networks. A failure re-enables the network and
  asks for `cmConnMode auto` again, keeping the last known status and saying "Could not disconnect." rather
  than the generic read error; the helper's exit names the failed step in the log (10 radio, 11 connection
  state, 12 no route took, 13 it came back past the disconnect pin, 17 it came back past the disable too,
  15 it came back with no usable `wpa_cli` at all, 14 no final read). Joining, adding and turning the radio
  on restore `auto` too. It is a change like a switch: one at a time, and success clears the current name.
- **Reads** run only while the sheet is up (as the Share card's): everything as it opens, the saved
  networks once more when the radio comes on if they could not be read while it was off, everything once
  more after a refused switch, the network connected to while a switch is under way, or for 45 s after
  a tap while the radio is on with no connection. A quiet scan of Nearby runs every 20 s while it is idle
  with a list; `wifi_scan_quiet` keeps the old order and merges each name's new signal, security and known
  flag, drops names that left, and appends new ones. Its failure leaves the old list and says nothing. A tap
  on Rescan while it runs accepts it as the rescan instead of clearing the list. A tap on any change (join,
  add, delete, disconnect, radio) cancels a running scan and starts at once; the 20 s wait starts when a
  scan's answer returns, so a slow scan is never followed straight away by another one.
- **Passwords** never leave the helper (docs/KINDLE.md, Wi-Fi): the profileData reader keeps essid values
  only and gives no name at all for any format it does not know. A password goes from the masked keyboard to
  the helper's stdin, is turned into a PSK, and is wiped from the keyboard on Done/Cancel; it is never in
  argv, the environment, output, logs or scenario recordings, and the keyboard's probe returns empty for a
  secret. Names cross in hex and are checked again in Rust (1 to 32 bytes, no control character; anything
  else fails the whole report closed). No name is logged.

## Settings > Gestures and page finger shapes (Index phase 3)

The Settings bottom row has six cells: KOReader, Pair (Controller until 2.0.0-beta.2), Wi-Fi (2.1.0-beta.2),
Gestures, Updates, Done. Pair, Wi-Fi, Gestures and Updates share about 810 px upright: evenly while the
longest word fits a quarter (English, Japanese), else each as wide as its word needs (none under 160 px)
with the rest shared out (Spanish: "Actualizaciones"). The tap points are in docs/SIM.md.
Buttons and Gestures share the nine registry groups and row descriptors from `actions.rs` (seven until 2.4,
whose Selection and Pens come last, so that the groups before keep their places).
Source masks expose every action to PEN. Hold eraser is pen-only in Gestures (hold/drag slots),
and pan/zoom are PEN-only Pages actions 82/83 (drag slots). Keys/pads cannot learn their own
Enable shortcuts or Bluetooth-controller switches; calibration stays outside the registry.

The Gestures sheet has a master on/off row, an ideas line, nine group rows, Reset and Done.
Groups filter for TOUCH, SHAPE or PEN, show the first available binding in that order and a
96 px medoid thumbnail for a recorded shape. `+N` counts other action/source bindings once
per source, including both members of a pair. Unsupported three-finger bindings on a two-slot
panel and unsupported pen buttons do not appear. Paired rows learn one member at a time.
A hold clears touch, shape and pen sources for the row (both members of a pair); Reset restores built-ins and confirms first when shapes exist. It also
recovers from an unreadable file. Learn/clear use copy-save-swap: failed persistence leaves the
live map and record card intact.

The record card keeps three sample slots and Use, Try again, Disable and Cancel. Disable saves
"nothing" for the action, the built-in defaults included (both members of a pair), so its row
says "no gesture", then closes the card. First input selects a
pattern, one-finger swipe, shape or pen-button gesture. Paired rows continue to the second member after saving the first. Patterns can be accepted with Use after a valid attempt;
shapes require two consistent samples, with an optional third. Conflict and accidental-slip
checks run before saving, with progress/refusal text in the line's own rectangle. Moving a
binding names the losing action; replacing a carried newer shape requires an explicit second
Use after the warning. Try again resets the attempt, Cancel returns without saving, and no
attempt within 10 s closes the idle card. Pen taps on either surface are UI input, never ink.

On a notebook page, capture arms only in the eligible idle view with gestures enabled and at
least a shape or one-finger binding. A stationary clock-corner tap stays Pending and belongs to
the clock; deliberate motion can become a shape. Pen arrival, another contact, sleep or a
screen/layout change aborts capture. The dotted, outlined black/white trail is drawn only on
the screen canvas; it never enters the page, undo stack, exported PNG/PDF or autosave. The page
backing restores the trail, including over the Links bar. Refusals fade; a first unknown shape
can show the one-time tip (`hints` bit 7). Match dispatch uses the common action path. A shape that
fires names its action in a toast (1.2 s) only when the action did something (2.0.0-beta.2): when
the app's count of redraws asked for (`App.changes`, counted by `app_invalidate`; the settle after
writing, a refresh of what the panel shows already, is not counted) or its settings changed. Next
page on the last page, Previous page on page 1, Clear page on an empty page, Undo and Redo with
nothing to undo or redo, Close menu with nothing open, and a zoom or a scroll that leaves the view
where it was (at the most zoom or the least, past the first or the last page: `view_moved`, nothing
drawn) fire with nothing said, as does an action that raised its own toast, switched the screen or
opened the Pages view.

| Surface/event | Refresh | Contract |
| --- | --- | --- |
| Two-finger swipe/tap | Action's own refresh | Nothing while moving |
| Pan/zoom, late zoom, re-grab | Fast at most every 180 ms of event time; Ui at PinchEnd | Re-grab delays the end by at most `grace_ms` |
| Finger-shape trail | Fast, own flush, at most 25 Hz | Never pen mode/live ink; do not merge a trail frame into Ui |
| Match | Ui of trail rectangle, with action refresh | One GL16 per shape, counts toward every-30th Full |
| Reject | Fast thinning, then Ui after 250 ms | No Full flash |
| Abort by pen | Fast restore, then writing settle | Never GL16 while pen is down |
| Record reason/progress | Ui of that line only | No whole-card redraw for a changed reason |
| Gestures open/group/close | Ui, as Buttons | Existing sheet behavior |
| Invert/theme/language | Full | Deliberate screen changes |
| Other actions | Existing action/kind refresh | No device read or new wait in input dispatch |

`TG_TUNE` remains provisional without the owner trace. Synthetic replay exercises transitions
and persistence; it does not establish real-hand success rates, false-fire rates or e-ink
appearance. The pending study and the shape freeze gate are in [TOUCH-STUDY.md](index-hook/TOUCH-STUDY.md).

A refusal without a trail or previously recognized pattern uses `draw_record_line` (line-only
Ui). A candidate/sample change or removal of a trail redraws the card's dynamic area to restore
its pixels and button hit regions. Neither path demonstrates a measured device refresh.


## Pen-button recording and dispatch (Index phase 6)

`penbutton.rs` is the pure, allocation-free recognizer shared by editor and Library. Each owns
its own `PenButtons`. `App.pb_config` derives waits from live double/triple bindings through
`app_gestures_sync` after load/save/reset; this recomputation performs no I/O. Event timestamps
use wrapping u32 milliseconds. A click is at most 450 ms with no nib contact, multi-click gaps
are at most 350 ms from release to next press, and the result resolves 350 ms after final release.
A single click fires immediately only when neither double nor triple is bound. Hovering holds
begin once at 1200 ms. The recorder always waits for a possible multi-click, even when none is currently bound; runtime
waits still depend on bindings. No pen slot has a built-in action since 2.1.0-beta.2 (the hold's
Clear page fired with the pen hovering, under a finger resting on the button: issues #36, #39);
`gesturemap_retire_old_defaults` reads the old built-ins a file holds (RC1's triple and hold pair,
or the triple=nothing and hold pair rc.2 to 2.1.0-beta.1 wrote after it) as the new ones, unmarked,
while a hold given Clear page alone stays the owner's. Both owners tick only after the input queue is drained, so a queued release
cannot be mistaken for a hold. Proximity loss cancels a pending sequence and ends capture.

While the card is active, PenButton, proximity, contact and lift feed only its own recognizer.
Fire/HoldBegin/DragBegin select a pen key; endings only end recognition. No editor action fires
and no stroke enters the page. Drag recognition updates state at contact but defers its
card/line Ui (GL16) display until lift or proximity loss. A nib tap starting on Use/Try again/Cancel uses normal Library
pointer handling; a button drag cannot activate them. All ten Button/Button2 labels are translated
and wrap at 64 px in the existing pattern area. The new card body mentions the pen; hold-eraser
and pan/zoom refusals fit the same bilingual two-line status area. Save still uses
`gesturemap_set` on a clone, atomic persistence, then map swap and timing sync. Existing shape
first-Use checks, reassignment confirmation and newer-version replacement remain intact.

In the editor, a bound pen drag owns `Owner::PenDrag` and raises capture-blocked, preventing
page or Live view ink. Unbound drag uses Settings' side-button ink. Pan/zoom use Fast refreshes
at most every 180 ms and Ui at the end; actions use their own refresh. Hold eraser starts at
press for either its hold or drag binding and ends at release, coexisting with held keys.
No GL16 or toast is submitted while the nib is down; deferred feedback appears after lift.
Hardware BTN_STYLUS2 capability gates Button2; Eraser slot lines are always carried, never live.

Map layout results carry their notebook ID. A closed or different map ignores the completion;
a matching open map adopts it only when idle. Failed map opens discard their partial state.
Seed positions stay in memory, so neither closing a map nor changing its view can publish seeds
as a completed cache. A short `graph.ini.lock` transaction serializes preference changes with
the child's final read/merge/write; layout computation happens before that lock is acquired.
Reopening a map retains its running or queued layout job, so the completed layout is still adopted
and an older cached view cannot overwrite it on close.

Clear page saves removal of the current page's links before touching its ink, then records one
`ActKind::Clear` carrying the removed strokes and `LinkEdit`. A link-only page still gets this
step. Undo/Redo applies both parts; a failed link save reverses the tentative ink operation and
keeps the Clear step for retry. Initial Clear save failure leaves ink and history unchanged.
Run from a gesture or a shortcut (`editor_shortcut_in`), a Clear that cleared something raises
its own toast, "Page cleared. Undo brings it back." (4 s), in place of a shape's action name: the
way back is one Undo. The toast is an overlay with no controls of its own (drawn at each present,
never stored in the screen, mirrored to Live view as a layer), so it points at Undo rather than
carrying an Undo button. The toolbar's broom, in sight as it is tapped, says nothing (the
owner, 2026-11-04).

## Lasso select and scoped erasing (2.0.0-beta.2)

The binding design is docs/beta2/LASSO-DESIGN.md; this is where it lives in the code.

- `rust/src/lasso.rs` (pure): the lasso as a crossing table with non-zero winding; enclosure judged by
  each ink stroke's visible spine (samples no later erase stroke in scope covers with its hard core): half
  of what shows inside, or the middle of what shows for strokes under 1.5 mm; links that come along; the
  erase strokes that go with selected ink (after it, in scope, meeting its tiles); the group, with each
  distinct floor of those erase strokes encoded as a marker; seeds; where a paste goes; `lasso_place`,
  which appends a group at the end of a page drawing it onto the page canvas as it goes and decides each
  floor plain (its snapshot is the paper under its strokes' tiles: no marker, exact in older versions) or
  scoped (a free layer).
- `rust/src/page.rs` `render_from`: the renderer's floors. A page with no marker takes the old path
  unchanged; at a marker the canvas over the union of its scoped strokes' boxes is copied, and those
  strokes restore toward it. `page_render_from` draws appended strokes onto a canvas of the page before
  them (a paste or a move draws only the group).
- `rust/src/clipboard.rs`: `root/clipboard.qpg` (FORMAT.md, The clipboard).
- `rust/src/history.rs` `ActKind::Lasso`: the ink taken off plus an Add of the strokes appended, with
  the carried links' records, one step; undo and redo swap the step's canvas patch (instant on dense
  pages). `undo_redo_link` swaps the patch for lasso steps with links, and rolls the ink back if
  links.ini cannot be saved.
- `rust/src/editor/select.rs`: Select mode (`SelState` Off, Armed, Lasso, Selected, Dragging), its bar,
  the gestures (Move, Copy, Cut, Delete, Paste) and the scripts' probes (`editor.select`, `selected`,
  `sel_links`, `sel_box`, `clipboard`, `layered`, `page_links`, `lasso_ms`; `tap panel select.<button>`,
  `tap panel picker.select`). Moved ink goes to the end of the stroke order, on top of what is there.
  While Select mode is on the panel's tool button shows the lasso, selected (no pen is), and the early
  Live ink hook draws nothing (`editor_pen_not_ink`). `sel_hold` is `select` held on a pen button's hold
  or drag (`pb_out`: the drag's contact is not claimed, so it reaches `sel_down` as the lasso);
  `sel_tick` and `sel_finger_hold` paste on a long press (`HOLD_MS`, the link card's hold). Cut
  copies, then deletes; a delete refused after the copy puts the clipboard back (`clipboard_snapshot`,
  `clipboard_restore`). A lasso step's dirty rect leaves out floor markers (history.rs `bbox_of`), so its
  undo refreshes only the group's place.
- The drag (select.rs `drag_step`, `drag_tick`, `DragView`; 2.0.0, the owner's report of 2026-11-05 that a drag of
  shading or of many strokes was "horrifically slow"). Until 2.0.0-beta.2 each pen sample composed and DU-refreshed
  the box joined with the bar (1680 x 365 px on his page), the selection's halo walked again every time: about
  22 ms a sample on the Scribe, one sample a loop turn, while the pen reports every 2 to 3 ms. Now a sample only
  records the newest place (`drag`, clamped to the page) and when it changed, none until the pen has strayed
  DRAG_SLOP_MM (1 mm; a finger, `finger_slop`) from where it came down (`dv.left`), so a tap that wobbles a pixel
  is a tap; the editor's tick (`sel_tick`, once a loop turn, after the turn's samples) shows it when
  `display_fast_busy` says the last DU is off the panel (never queued in the driver: at most about 5 a second at
  25 C) and PREVIEW_MS (120 ms) went by since the last show, or the pen kept still PREVIEW_PAUSE_MS (50 ms). The
  first move begins the display (`drag_begin`): the bar's rect and the outline's strips are composed again without
  them (`bar_hidden`, `outline_off`: sel_draw draws the outline where the screen shows it, the place last shown),
  then the page's part of the screen (lasso_clip, 4.6 MB at most) is copied as the drag's base; no memory for it,
  and each show composes its strips instead. A show (`drag_show`) puts the old outline's strips back from the base,
  draws the new outline (`draw_outline`, the same shapes sel_draw draws), and refreshes each strip by a DU flushed
  on its own (`drag_present`, the link card's border strips' way: `dither_strips` is linkcard_strips' shape; two
  join only when one rect over both covers no more), so no refresh spans the box's gray inside. sel_draw copies
  whatever compose made of its rect into the base first (it is the last layer), except for Live view's composing
  without the panel, so a panel repaint or any compose during the drag keeps the base true; a show waits while a
  sheet, the peek or the Library's settings are in front. Each show adds the old outline's ink to the DU wear; the
  first, the bar's rect. The halo and the ink are drawn only where the first move composes the outline's four
  strips. The lift (`drag_done`) is as before: `sel_move` with the newest place, shown or not, then one Ui refresh
  of every place the drag refreshed (`outline_rect`) and the overlay, the base freed; Back, an undo or the `select`
  action in the middle (`sel_deselect`, `sel_off`) free it too. A sleep in the middle ends the drag as a cancel
  (`editor_suspend` calls `sel_cancel`, as `owner_cancel` does for a lost lift): the bar is not laid out while it
  is away, so a drag that outlived its lift would leave its buttons answering at their old place, unseen; a down
  that still finds a drag with no owner ends it as a cancel and is swallowed (`sel_down`). Its log line: `lasso:
  drag samples= shows= px= inked= copy=`. Probes: `editor.drag_samples`, `drag_shows`, `drag_shown`, `drag_inked`,
  `drag_copy`, and the runner's `live.frame.stale` (Live view's frame against the screen).
- Turns (2.4, issue #375; select.rs `sel_turn`, lasso.rs `Turn`, `turn_spot`, `lasso_turned`, `link_turned`, brush.rs
  `brush_tip_turned`): under a selection the bar has a second row, Rotate left, Rotate right, Flip horizontal and
  Flip vertical (`SelBtn::TurnLeft` ...; `layout_bar` shares the bar's width among them and Apply pen, below, each
  in proportion to the width its label needs, their labels at the size the tightest needs). A turn is a move whose group is turned first: the eight turns and flips of a square as an
  integer matrix about the page's origin (a point's coordinates swapped and negated, nothing rounded), then put
  back about the middle of the selection's box by whole pixels (`turn_spot`; an odd difference of width and height
  rounds half a pixel up and left, the same for every turn of that box), moved onto the page where the turned box
  would pass an edge. A quarter turn of a box taller than the page is wide, or wider than it is tall, is refused:
  its button is greyed and its tap does nothing (`btn_on`); a flip always fits. Through `sel_place_from`, as a move
  and a resize go: one undo step, the carried erasing turned with the ink, carried link areas and outlines turned
  (`link_turned`, then `link_placed`), the selection following its ink. What has a direction turns with the points:
  each point's tilt (a vector in the page's frame), and the tips with one (`brush_tip_turned`: the fountain pen's
  italic nib, four variants; the calligraphy pen's upright lean, two; the highlighter's fixed edge, vertical or
  flat), so a turned stroke draws as the stroke drawn and turned (test_lasso_turn: within a gray level, pixel for
  pixel; grain that belongs to the paper shows the tooth of its new place, as a move's). A version that does not know
  those tips draws them with their tools' current tips, so the renderer's fingerprint page has a stroke of every
  tip variant (page.rs `page_ink_fingerprint_strokes`): the pictures 2.3 keeps of a page with turned strokes are not
  2.4's, nor the reverse, and 2.4 draws every preview, card and kept drawing again once. Exactness: moving a turned
  point back onto the page is an f32 sum, so a turn of the last turn's result would round again; instead the
  selection keeps itself as it was before its first turn (`TurnBase`: the group lifted then, its box, every turn
  since together, and the ids and link seeds the last turn left, which it holds only while they are the
  selection's), and each turn puts that group down turned by all of them, so four quarter turns or two flips give
  back the very points and the box where it was. A move, a resize, a paste, a new lasso, the mode button, an undo,
  Done or a page change drops it. No handle turns freely: a free angle would leave the axis-aligned box and link
  areas and the nibs' fixed directions, which only quarter turns and flips keep. Probes: `editor.sel_turns` (the
  turns the row can do now, by their `tap panel select.` names: `rotate-left`, `rotate-right`, `flip-h`, `flip-v`),
  `editor.sel_turn` (every turn since the selection was made, together: `none`, `right`, `half`, `left`, `flip-h`,
  `flip-v`, `flip-d`, `flip-a`). Log: `lasso: turn <turn> total <turns> dx= dy=`.
- Apply pen (2.4, issue #398; select.rs `sel_restyle`, `restyle_pen`, `sel_ink`, lasso.rs `lasso_restyled`,
  `restyle_changes`): the second row's first button (`SelBtn::Restyle`, `tap panel select.apply-pen`) gives every
  selected ink stroke the pen in use: its tool, the tip that pen's new strokes get (`brush_tip_current`: the
  highlighter's vertical edge, every other pen's first tip) and every field of its Pen feel (all thirteen
  ToolParams), each stroke keeping its points, its seed and its other ext bits (the colour byte, ext[2]'s flags). The
  pen in use is the one the next stroke would be drawn with (`pen_drawing_tool`: the tool button's pen while the
  eraser is in use, as a stroke drawn then takes) with its feel from settings; white mode is not a pen and is not
  applied (ink stays ink). Apply pen offers no list of tools, so every pen the picker can give is one it applies: the
  Highlighter's Shader tip (#400) is the Shader in use, its own kind and feel, and Apply pen gives the selection
  Shader strokes (the highlighter's variant 3 in the page file); the edge picked again, the Highlighter's own. Each
  stroke is made again as the pen draws one (`stroke_new`, `stroke_mark_tip`, each
  point appended), so its box is the new pen's reach and it draws pixel for pixel as the same points drawn with that
  pen (test_lasso_restyle, eight pairs of pens). The Ink pen keeps its own tool in memory and is written as the
  fineliner with tip variant 1, as every Ink pen stroke is (docs/FORMAT.md): the page format is unchanged. Widths a
  resize scaled (`lasso_scale_widths`) become the pen's own, as drawn at 100%: Apply pen means "this, drawn with my
  pen", and a resize after it scales them again. Erase strokes (white ink, the precise eraser's marks) and floor
  markers are left as they are. It is a move by zero whose group is restyled first (`sel_place_from` with a pen, as
  a turn is a move whose group is turned): one undo step, and an undo gives back the very page. As with a move, the
  restyled ink goes to the end of the stroke order with its carried erasing copied unchanged, and the erasing left
  behind still erases what was under it; a wider pen can show past erasing made for the narrower stroke (that ink
  was never there to erase), and a page with no free floor layer refuses it as it refuses a move. Carried link areas
  stay where they are and no link record is written. With Exact area the plan's inside pieces are restyled (each
  with the fresh seed a cut gives it), the parts outside left as they were. The button is greyed, and its tap does
  nothing, while no selected stroke would change (`restyle_changes`: another tool, another tip, any field's bits),
  so it never makes an empty undo step. Its label, "Apply pen", is the row's shortest that says what it does; the
  row shares the bar's width in proportion to each label's need, so on the smallest screen (1404x1872) Classic drew
  all five at the usual 44 px and Gothic at 34.8 px, the size the turns alone already had there; with Save sticker
  the sixth (below) Classic draws the row at 37.5 px (35.5 on 1404x1872) and Gothic still at 34.8 (select.rs
  `apply_pen_fits_the_second_row`, six sizes, both styles); the bar's size is the turns' bar's. A share narrower
  than its label needs on two lines at the small size (`ui_button_two_line_w`: a translation's longest line at its
  best break) is raised to that width, the other shares paying in proportion, so no word is cut
  (`the_second_row_cuts_no_word_in_translations`: Spanish on 1404x1872 had cut Aplicar herramienta). Probes:
  `editor.sel_restyle` (1 while Apply pen acts), `editor.sel_tools` (the selected ink's tools, each once, in page
  order). Log: `lasso: restyle tool=<tool> changed=<strokes>`.
- Stickers (2.4, issue #403; stickers.rs, stickersheet.rs, select.rs `sel_save_sticker`, `sel_place_sticker`,
  `sel_paste_group`): a selection saved to place again. Save sticker, the second row's second button
  (`SelBtn::SaveSticker`, `tap panel select.save-sticker`), lifts the selection as Copy lifts it (`sel_lift_visible`,
  the part of `sel_copy` both share: the visible selected ink and its carried erasing, the page left as it was),
  makes it ready (stickers.rs `sticker_prepare`) and opens a keyboard to name it (editor.rs `sticker_naming_open`,
  2.4: the owner on 2.4.0-beta.1, "putting the name in right when you make the actual sticker itself just
  makes more sense"): docked along the bottom, titled "Name the sticker", on the name it takes with none typed
  ("Sticker 3") selected, so that typing replaces it, as Save pen's keyboard opens. Done (or Enter) writes it as
  `root/stickers/<name>.qpg` (`sticker_write`; docs/FORMAT.md, Stickers), the name typed cleaned
  (`sticker_name_clean`) and numbered where taken, or with nothing typed or the offered name left, the first free
  "Sticker N" at that moment; Cancel (its key, Esc, Back, Close menu, or a contact that came down off the keyboard)
  writes nothing, the selection as it was. While it is up every contact is the keyboard's, a paired keyboard types in
  it (`app_type_text`), every action but its Cancel is refused, and the selection's box and bar go, as under a sheet;
  what would refuse the save (no ink, too large, the library full) says so before it opens. Probes:
  `editor.modal` `sticker-name`, `editor.keyboard`, `editor.text`, `editor.caret`; `tap panel stickername.key.K`.
  Logs as before (`lasso: sticker saved ...`, `lasso: sticker not saved (...)`), and `lasso: sticker not saved (its
  naming cancelled)`; the name is never logged. The sticker: its ink box moved to the origin
  (lasso.rs `translated`, floor markers left in place), no links (the owner: a placed sticker is ordinary ink; the
  toast says "without its links" when it had some), no source. It is no edit: no undo step, the selection stays,
  and a read-only page saves too. The tool picker's Stickers, left of Select in its title row (not in Pin mode),
  opens the Stickers sheet in the Paper sheet's place and grid (`paper_sheet_rect`, as the Templates sheet): the
  library newest first, a page of tiles at a time, its count in the header ("Stickers (12)"), an empty state that
  invites a first sticker from a selection. Previews are drawn
  in the editor's own process, one tile a tick from the editor's tick while no contact is down: the sticker read and
  drawn by plain `page_render` (which reads the pens as it goes, so a dense sticker never stalls the pen), fitted into
  its tile and never enlarged, kept while its page of tiles is on screen; the tiles drawn go to the panel together,
  every 300 ms at most or with the page's last (`stickersheet_tick`). No preview is kept on disk. A sticker that does
  not read keeps a crossed-out tile and a tap on it says why, so a later version's sticker never vanishes from the
  list. One whose drawing would take more than `stickers::STICKER_WORK_MAX` (`page::strokes_work_bound`, a bound on
  its dabs' work read from its points: the path's dabs, real ink's still dabs and a Spray's blots, each proved by
  test_brush to cover a dry run's for every tool, tip and erase texture) does not read either ("Too large for a sticker."), so no tile holds the sheet
  up while it draws, and no such sticker is placed. A sticker reads with no links and no source whatever its file
  names (`clip_group_parse` passes a sticker's link text over), so a placement never adds a link; a box other than
  the page's at the origin over its ink, more than `STICKER_FLOORS_MAX` (16) floor markers (a user layer's marker
  is one, #408), or a landing marker (which only a page's writer puts last), and it does not read.
  A name is shown without the characters that draw as nothing or turn text (`sticker_name_shown`, upload.rs
  `unseen`), and cleaned of them when saved. A tap on a tile closes the sheet and places the sticker (`sel_place_sticker`): Select mode entered when it is
  off (left again if the page refuses), then the paste's own path with the view's centre as its spot
  (`sel_paste_group`, the part of `sel_paste` after the clipboard's read: `lasso_place` and `add_placed`, so a
  sticker lands on the layer a paste lands on and the layers editor's contract holds), selected, one undo step. A
  read-only page refuses the sheet, as it refuses Paper. The sheet is where the library is kept (the owner,
  2026-12-07: Files leaves sticker files out of its default list, a collection is not a folder of files). Edit, at
  its header's right (Done while on), turns a tap on a tile into choosing it, and the bottom row into Rename (one
  chosen) and Delete (one or more). Rename opens the on-screen keyboard over the sheet on the name
  (`stickers::sticker_rename`): Files' rules for a name (`fsview_name_check`, its words for a refusal) and no name
  another sticker has without regard to case, a refused name kept on the keyboard to change; the file is renamed
  through the storage layer (`FsStorage::rename`, never over an entry). Delete moves the stickers chosen to Grimoire's
  trash as Files' Delete does (`stickers::sticker_trash`, `FsStorage::trash`, a record beside each), one at once and
  more than one after a question in the sheet ("Delete 3 stickers?", Keep them or Delete) that must have been shown
  before it is answered (`app_ask`, `app_asked_seen`); one toast says where they went, and Files' Trash restores
  them to `grimoire/stickers`. Back (and Close menu) goes one layer at a time: the keyboard, the question, Edit, the
  sheet. The keyboard is the editor's like any other (`editor_keyboard_area`, its tick, the touch context), so a
  hardware keyboard types on it. `stickers` stays one of Grimoire's folders for the user's files (fsview.rs
  `OWN_WRITABLE`, `write_zone`), so trash and restore work, and Files with All files renames and deletes there too.
  Probes: `stickers.count` (the folder's, any screen), `stickers.sheet`, `stickers.names`, `stickers.ready`,
  `stickers.failed`, `stickers.page`, `stickers.pages`, `stickers.title`, `stickers.edit`, `stickers.chosen`,
  `stickers.asking`, `stickers.keyboard`, `stickers.text`. Log: `lasso: sticker
  saved n= carried= ms=`, `stickers: saved one (<strokes> strokes, <bytes> bytes)`, `stickers: the sheet opened on
  <n> stickers`, `stickers: a sticker placed n= ms=`; names never.
- The stickers that come with Grimoire (2.4, issue #470; stickers.rs `sticker_defaults_at_start`, from `app_init` at
  every start, after the clipboard is cleared): five pixel art pieces the maintainer drew, `assets/stickers/<Name>.qpg`
  built in (assets.rs `STICKERS`, a table of set, name and file: Apple, Eye, Flower Pot, Fountain Pen, Guitar, all set
  1, not translated), so a first Stickers sheet is not empty. `root/.default-stickers` (`STICKER_DEFAULTS_MARK`)
  records the highest set given, and a start writes only the entries of a set higher than that
  (`sticker_defaults_write`): nothing once set 1 is recorded, and a later version's set 2 alone where set 1 was given,
  so a set-1 sticker deleted never comes back. Unless 16 MB (`STICKER_DEFAULTS_ROOM`, the margin a PDF import keeps)
  stays free on the storage after them (`pdfimport::storage_space`, one statvfs), none is written and no record: they
  are written unasked and must not take the room a page's save needs. Otherwise the folder is made once and each is
  written by `sticker_write_as`, `sticker_write`'s own writer (atomic), under its own name; `names_taken` and
  `stickers_list` are read once, and each one written is counted in. One whose name the folder has (case ignored, any
  entry) is left out rather than numbered, and a full library (`STICKERS_MAX`) leaves the rest out. The record is
  written when no write failed, so a start on a full storage writes what is missing at the next; after it, a sticker
  deleted or renamed stays so. Written in the owner's order, they list newest first as Guitar, Fountain Pen, Flower
  Pot, Eye, Apple, also where the storage keeps whole seconds (equal times list the higher name first). A failure is
  logged and the start goes on. Log: `stickers: too little room on the storage for the ones that come with Grimoire:
  they are tried again at the next start`; `stickers: <n> of the <n> that come with Grimoire written (<n> names taken
  already, <n> past the library's cap)`; `stickers: one that comes with Grimoire was not written (<error>)`;
  `stickers: the ones that come with Grimoire are tried again at the next start` (after a failed write, or the folder
  not made); `stickers: the record that they were given was not written: they are tried again at the next start`;
  names never. Scenarios: z_sticker_defaults_1_fresh, z_sticker_defaults_2_restart (its next start); the other sticker
  scenarios start with the record in place (`# copy: tests/fixtures/stickers-given`), their library empty.
- `rust/src/lasso_live.rs` (pure): the live selection preview (docs/beta2/PIXEL-LASSO.md 2). Each sample a
  stroke is judged by (`judged_samples`, shared with the lift; lengths in fixed point, 1/64 px) keeps its
  winding as the integer sum of the lasso's edges' contributions, computed with the one crossing expression
  `Lasso::new` uses (`edge_rows`, `edge_cross`). Folding points pn+1..pm subtracts the old closing edge's
  contributions and adds the new stretch's and closing edge's: only samples between the first and last
  crossing of that small polygon in their row can change, found through a 64 px grid of the ink's boxes
  and 32-sample chunks. A full lasso (every other point dropped) and one taller than the table's 8192 rows
  answer from a fresh crossing table. The lift takes the preview's answer (`lasso_select_from`) when the
  page is unchanged (`holds`), and debug builds assert it equals `lasso_enclosed`. select.rs folds a batch
  PREVIEW_MS (120 ms of input time) after the first point waiting, or at once when the pen pauses 50 ms
  (`preview_tick`); the strokes whose halo flipped are drawn again in at most 6 merged fast refreshes
  (DU wear counted), and the lift's Ui redraw covers every one. The halo (`sel_draw_halo`, in compose
  under the panel) is a dither band 3 ui px wider than the ink each side with the page's pixels put back
  over it by a min, so ink stays on top; it stays on the selection. It goes along the ink as the page draws it
  (2.2, issue #187: it went along every point, so a lasso drew a dithered ghost of each word erased wholly and
  bridged each erased gap). `stroke_shown_runs` (lasso.rs) gives the runs of a stroke's spine that show on the
  page canvas against the page's paper alone (`Drawn`, `drawn_page`; the paper made by `halo_paper`): for a
  stroke an erase stroke after it in scope reaches (layers and floors as the enclosure takes them), a place of
  its spine shows where no dab of those reaches its ink, not where one hides it by the enclosure's estimate
  (`hides`), and elsewhere when the page shows its ink across the stroke there (a pixel darker than the paper by
  more than `INK_SHOWS` levels in a strip square to the spine, the ink's radius each way and a pixel along)
  and, at a sample of the spine, near it too (the pixels within its ink's radius as dark as one black pixel in
  all, each counted past `INK_SHOWS` levels), leaving out pixels one of those erase strokes covers with its hard
  core (ink drawn there after the erasing is another stroke's). The places are the spine's samples (up to a
  millimetre apart) and, between two that both show where erasing reaches, places at most 2 px apart
  (`places_between`), so a cut that passes between two samples has one inside it (a dot, whose spine has no
  direction, is judged in its ink's radius alone). So ink erased by several passes, a small eraser's or a
  resize's, or cut across by a pass narrower than the ink is wide (the ink either side of the cut is within
  the ink's radius of its middle, but not across the stroke there), gets the halo the page shows. A run beside
  a hidden stretch ends where its ink stops, less the ink's radius, so the band stays out of a narrow gap. The
  preview's halo and then the selection's find it once for each stroke while the page's stroke count and
  newest stroke stay (`halo_shown`, `SelMode.visible`), and the lift hands over what the preview found. Ink
  the page shows none of has no halo, and the preview sends no refresh when it flips. The exact-area preview
  draws only the judged samples the page shows and never joins two across a place it does not. Without the
  page drawn to go by, the estimate stands in. Probes: `editor.halo` (strokes with a halo, as `sel_draw_halo`
  finds them: `halo_items`, `halo_shown`), `halo_found` (how many times the halo found what shows of a stroke
  since the lasso began), `preview_batches`, `preview_refreshes`, `preview_reused`, `preview_rect`,
  `lift_rect`, `lift_covers_preview`.
- Exact area (docs/beta2/PIXEL-LASSO.md 1): `stroke_dabs` runs a stroke's brush dry with
  `BrushState.dab_log` (brush.rs: the dry branch pushes each dab's sample, radius and calligraphy nib) and
  `stroke_cut` splits it into runs of dabs on one side of the lasso: a later piece starts at its first
  dab's own sample (its spacing from there walks the stroke's line), an earlier one ends half a spacing
  past its last dab, new points stored as the file stores them (`sample_as_stored`). A calligraphy piece
  starts with a point leaning so its nib starts at the stroke's smoothed nib (`brush_tilt_for_nib`) and a
  second point at the same place with the pen's tilt; one whose tilt widens or lightens it is not cut
  (`stroke_cuttable`). `lasso_cut_plan` takes ink whole when its box is inside (`Lasso::rect_inside`) or
  every dab is, cuts what crosses, judges beta.5 linked ink and short strokes (under `LASSO_SHORT_MM` of
  what shows, as the preview's halo shows them) by the whole-strokes rule, and areas on the cut view. select.rs keeps the plan (crossing strokes by identity, their pieces) in `SelMode.plan` and the
  lifted lasso in `kept` (the mode button, `SelBtn::Mode`, judges it again); Move, Cut and Delete splice it
  in inside their step (`plan_splice`, the outside pieces at the original's place, so floors and erase
  strokes keep their order), and the step is `history_push_lasso_at` (the originals and the whole ink
  removed, the outside pieces and the placed group added, not contiguous); the old place is drawn again in
  the tiles of the ink taken and of the outside pieces. Copy splices in and out at once (`plan_unsplice`).
  The mode is a static for this run (`EXACT`); Shift or Alt held as a lasso begins (`hidkeys_mods_held`,
  which input_evdev.rs keeps as every attached keyboard's modifiers together, after each of their key
  events, resyncs and detaches) flips it for that lasso; `select-exact` (85) enters
  Select mode in it or toggles it. The live preview in exact mode (`LassoLive::set_exact`, `halo_list`)
  shows a crossing stroke's inside runs of judged samples and a solid tick halfway between an inside and an
  outside sample. Probes: `editor.sel_exact`, `sel_cut`, `page_sig_keep`, `page_sig_same`;
  `tap panel select.mode`.
- The eraser's Area mode (2.4, issue #399; settings.ini `eraser_mode` 2, inkmode.rs `PenAct::Area`, select.rs
  `sel_area_begin`, `area_erase`). Every contact the eraser mode applies to (the eraser picked, the pen's eraser
  end, the pen's button set to erase, Erase while held) starts in `draw_begin` as a lasso in exact area on a
  Select mode borrowed for that contact (`SelMode.area`, quiet): the same loop, live preview and halo, and the same
  close (`Lasso::new` closes the loop from the lift back to where it began). The lift judges it as the lasso's lift
  does (`lasso_done`), then, instead of selecting, hands what it took to `sel_delete`: one `history_push_lasso_at`
  step, crossing strokes cut along the loop and their outside pieces kept, the erase strokes that go with the ink
  and the links it carries taken as Delete takes them. A loop around nothing does nothing and pushes no step; a
  contact cancelled (its lift lost, a sleep) erases nothing. Nothing of Select mode shows: no bar (the
  overlay's rect is empty, so the Armed bar never joins the one-rect flush), the panel keeps the pen
  (`sel_mode_shown`), a still pen does not paste (`sel_tick`), and the mode ends with the contact whatever happened
  (`sel_settle_hold`, `sel_drop`). The early Live ink hook draws nothing for the loop (`editor_live_style`). The
  refreshes are the lasso's: the preview's merged fast ones while it is drawn, and one Ui refresh at the lift for
  the loop and the ink that went. Pen feel's practice pad takes whole strokes in this mode, as its note says (a loop
  on the pad is not offered yet: docs/BACKLOG.md). Log: `eraser: area n= cut= erased=` (n=0 for a loop around nothing).

## Symmetry (2.4, issue #401)

Each ink stroke written again mirrored about the page's centre lines: Left-right (about the vertical one), Top-bottom
(about the horizontal one) or Four ways (both, and the two together, three copies). settings.ini `symmetry` keeps the
mode for every notebook (docs/FORMAT.md); the `symmetry` action (110, Editing, a Cycle: off, left-right, top-bottom,
four ways and off again) says the new mode in a toast ("Symmetry: Four ways"), and the tool picker's row under the
inks ("Symmetry: Off", selected while on, out of use in Pin mode as the inks are) steps it with the picker staying
open and no toast. The row is in the picker because the inks are: both say how the pen in use draws, and the
picker is where the pen is chosen; the toolbar is fitted and has no room to spare.

- What is mirrored: a stroke drawn with the pen (`Owner::Draw`) whose look is a drawing tool's, ink and white ink
  (`stroke_render_tool` not the eraser). The precise eraser's strokes are not, nor the stroke eraser, the lasso and
  Select mode, link making and the links' own strokes, none of which draws through `draw_end_stroke`. The mode is
  the one the stroke began in (`SymLive.mode`). A smart shape is mirrored as it snapped: while the pen holds still
  each copy shows the snap mirrored with the stroke's (below), and the lift keeps those.
- A copy (lasso.rs `stroke_mirrored`): the stroke turned by the mirror about the page's origin (`stroke_turned`, the
  per-stroke body of `lasso_turned`: points, tilts negated across the mirror, the tip's mirrored variant from
  `brush_tip_turned`) and moved back across the page by its whole width where the mirror flips x, its whole height
  where it flips y (`symmetry_spot`, whole pixels as `turn_spot`'s; `translated` leaves a coordinate the mirror does
  not move with its very bits). So it is the lasso's flip of the stroke put down at that spot, bit for bit, and draws
  exactly as that twin does (test_symmetry); a point at x lands at width - x, pixel column i on column width - 1 - i
  whether the width is odd or even, a point on the page on the page, a point on the centre line on itself. The page's
  own size counts (`pgw` x `pgh`), so a landscape notebook's 2480 x 1860 page mirrors about its own middle upright
  and sideways. Grain that belongs to the paper (the pencils' tooth) shows the tooth of the copy's place, as a moved
  or turned stroke's does.
- Seeds: copy k (1 to 3) asks for the stroke's seed mixed with k (`symmetry_seed`), then an ink copy's goes through
  `nav_new_seed_with`, as a new stroke's: no copy shares a seed with a stroke or a link of the page (a link's box is
  its seed's strokes, and a link made around the stroke must not take its mirror), and the stroke's look hashed on the
  seed stays a stroke's own. An erase stroke's copies keep its top byte, the texture white ink draws with. The copies
  are drawn before the stroke is on the page, so the seed is found when they are made (`sym_free_seed`: the page as
  it is, and the chain moved on past the stroke's seed and the copies' before it, which the page will hold first), the
  very seed asking with them on the page gives; the lift asks again, and a copy whose seed the page took meanwhile is
  given the new one and drawn again.
- White ink: each of the stroke and its copies is kept only where it whitened something (`BrushState.restored`), as a
  lone erase stroke is; a white stroke over blank paper whose mirror crosses ink keeps that copy alone.
- One step: the stroke and its copies are the page's last strokes, one Add step (history.rs `history_push_add_last`;
  undo's `take_off` and redo's `put_back` walk all of them, grimoire.log's undo line says "an add of 4 strokes"), and
  one patch of the tiles their boxes meet (`patch_capture_many` from `step_end_many`: the tiles between a stroke and
  its mirror are never compared). Shape the last stroke over such a step snaps the stroke and makes each copy that
  snap mirrored as it was, its seed kept, one Replace step of them all (`history_push_replace_many`; Replace undoes
  and redoes every stroke it holds); the copies are told by their points (`symmetry_mirrors_of`), and a step of
  strokes that are not a stroke and its mirrors snaps its last as before.
- Drawn live (2.4, issue #429): the copies are drawn onto the page canvas as the pen moves, so a person sees each
  mirror while writing and can change course by it. The pen comes first. `draw_sample` draws only the stroke, as with
  Symmetry off, and `draw_begin` only notes the mode: a stroke's first ink waits for nothing more. In the tick
  (`sym_follow_tick`, after the held shape's), once the loop has caught up with the pen (`input_drained`), the
  stroke's frame is flushed and only then do the copies follow (`sym_follow`): made at the first follow
  (`sym_ready`: each `symmetry_copy_new`, its seed, a brush of its own), then slice after slice, one copy at a time,
  each drawing up to 8 of the stroke's points it has not (each mirrored alone, `symmetry_sample`, the point the lift's
  `stroke_mirrored` has there, bit for bit) and sending its new box alone in a fast refresh (`sym_show_owed`). Paced
  as the panel is: at most every `SYM_FOLLOW_MS` (12 ms, one frame at 85 Hz) once the copies are all on the panel,
  so a copy keeps within a frame of the stroke and the driver gets one update a copy a frame, not one a pen sample;
  and within `SYM_FOLLOW_BUDGET_US` (1 ms) a follow, so the next sample (3 ms on) finds the loop free; a follow cut
  short goes on at the next tick. The headless runner's script batches take neither (`sym_unpaced`), so a scenario
  sees the same refreshes on any machine. One rect over the stroke and its copies would span the page between them,
  out of the pen mode's small-update path, so each copy's box goes alone, the size of the stroke's own frames, by
  the path they take (`display_present`, fast, while the stroke is live ink: no wait at the driver, on a marker or
  otherwise; display_fbink.rs). At the lift the copies catch up with the stroke's last points (`sym_catch_up`, after
  the pen's last frame is flushed), are kept with the seeds they were drawn with, and what they drew since their last
  refresh goes out the same way (`symmetry_show`); the boxes join the settle after the pen leaves, which puts their
  grays right with the stroke's. Drawn in turns, a stroke and a copy that cross (only near the centre lines) took
  their dabs in another order than a fresh render gives them, a level apart here and there in Smooth grays (the
  Shader's wash more; Solid and Dots draw the same pixels in any order): the lift draws the tiles two of them drew
  into again from the page (`sym_redraw_overlaps`, `stroke_mark_tiles` and `page_render_tiles`, base held for the
  step's patch), so the page canvas is always the page drawn afresh. While a shape is held the copies wait: each
  shows the snap mirrored, its region saved and drawn again with the stroke's before any snap is drawn, then the
  snaps in the page's order (`sym_snap_begin`, `sym_snap_draw`), each region a fast refresh of its own; moved on,
  each copy is put back as it was drawn and goes on (`sym_snap_drop`). Symmetry off costs one test a tick. Measured
  (rust editor.rs `symmetry_live_latency`, GRIMOIRE_SYMLIVE_BENCH=1, release, samples 3 ms apart, the modes taking
  turns stroke by stroke): the pen's own frame as soon with Symmetry off, left-right and four ways for every pen
  tried, p50/p95 on the host 4.7 to 4.8 / 8.8 to 9.2 us (ballpoint), 11.0 to 11.3 / 19.8 to 20.4 us (marker), 20.4 to
  20.7 / 39.8 to 39.9 us (Shader), and on the bench's Kindle model (the host's work 20 times as long, 130 us a
  refresh, each sample waiting for the pass before it) 0.23 / 0.31 ms, 0.35 / 0.53 ms and 0.54 / 0.93 ms in every
  mode; the four-way lift from 2.7 to 0.1 ms (ballpoint) and 6.2 to 0.12 ms (marker) on the host, the copies drawn by
  then. In the headless runner each of the stroke's frames stays its own size and is followed by the copy's (`fast
  595 774 112 34, fast 1155 774 112 34`; tests/scenarios/z_symmetry_1_draw.qs), and the lift has nothing left to send.
  grimoire.log says a lift whose copies took 40 ms or more (`symmetry: N copies kept at the lift in M ms`).
- Live view shows the copies as the panel does: their refreshes are the screen's (app.rs `live_push_screen`), so
  the tiles carry them a frame behind the stroke; the browser's own quick ink (web/live.js) draws only the pen.
- The guide (`draw_symmetry_guide`): a light dashed band 4 px wide on each centre line of the mode, drawn in
  `compose` over the page and under everything on it, as long as the page shows; dashes of the link outlines' 2 px
  checker (`canvas_darken_dither`), which only darkens (ink over it stays ink) and is 1-bit (a stroke's fast frames
  over it show it as it is), anchored to the page's corner so pieces composed apart line up. It is never in the page
  canvas, so never in the page file, its previews, kept drawings or exports (Live view shows the screen, guide and
  all). No guide over a peek at another page, a page that takes no ink, or the views that cover the page. A mode
  change composes each band where it was and where it is now and refreshes each in grays on its own
  (`symmetry_guide_refresh`; one rect over both lines would be the whole page): a grayscale refresh takes the 1-bit
  pixels off with no ghost.
- Probes: `editor.symmetry` (`off`, `left-right`, `top-bottom`, `four-ways`), `editor.guide` (the bands on the screen,
  `x y w h` joined by `;`, or `none`), `editor.symmetry_copies`, `symmetry_last`, `symmetry_ms`, `symmetry_shows`,
  `editor.stroke.N` (where stroke N starts and ends, its look and tip), `editor.seeds_distinct`, `settings.symmetry`;
  the picker's row is `tap panel picker.symmetry`. Scenarios: z_symmetry_1_draw to z_symmetry_6_live.

## Pixel art (2.4, issue #406)

A piece of pixel art is made in the pixel editor and leaves it as ordinary ink: cell strokes (docs/FORMAT.md, Cell
strokes), the ballpoint's tip variant 1. No new tool id, no pixel pen on the page and no new row in the tool picker
(the owner, 2026-12-07); the page format and its version stay.

- The grid (brush.rs `brush_cell_pitch`, `cell_of`, `cell_edge`): one definition for every cell stroke on a page,
  cells of n x 0.625 mm (n 1 to 19, the stroke's width) from the page's origin, a pixel in the cell its centre is
  in, worked in f64 so that a cell's edges come out the same wherever they are asked for. `cells_add` walks the cells
  from the first point's to the last's (Bresenham over cells) and `cell_fill` takes each pixel to the darker of itself
  and 255 - 17 x level (white ink with the variant: 255, whatever the paper, where other white ink gives the paper
  back), so cells are exact at any place, under layers' masks, in dry runs (their rects and the dab log) and in the
  tile cache. A cell stroke is never Solid
  (`brush_ink_solid`: a dark gray would turn black at Ink edges' Solid), its reach is a cell and a half
  (`brush_max_radius`), a turn keeps its variant (`brush_tip_turned`), and its record's box is its cells' union
  (page.rs `stroke_append`). Its drawing work is counted cell for cell (`brush_cells_work`, which page.rs
  `strokes_work_bound` uses for a sticker's budget): each cell the walk fills, as the dab log has it, exactly.
- The converter (pixelart.rs `pixel_group`): the one way a grid becomes strokes. Every painted cell covers what lies
  under it (the owner's rulings of 2026-12-07: a gray cell is its own gray over any ink, a white cell white even on
  lined paper), so it lays a white base first, one white cell stroke for each run of painted cells in a row whatever
  their values (white ink of the ballpoint's texture on the page, ext[1] = 0, so it covers the layers below too), then
  a stroke for each run of same-gray cells, exact over the white; points on the first and last cells' centres. A white
  cell is the base alone. Nothing for empty cells, so the eraser's cells let what is under the piece show (erasing
  makes see-through, the white swatch paints white). A row of w cells gives at most w + 1 strokes: 16,512 for 128 x
  128 (a checkerboard of two grays), 16,384 for cell and empty by turns, 256 for one gray all over; at the largest
  cells the worst takes about a third of a sticker's work budget. Its seeds come from a hash of the cells, so the same
  piece makes the same strokes.
- Placing keeps it on the grid: a group's spot (paste, a sticker, Place) is snapped so that its first cell stroke's
  first point lands on a cell's middle (lasso.rs `cells_spot`; select.rs `cells_spot_on` also keeps the box on the
  page), and a move by whole pixels draws the same cells wherever it lands, since a cell is filled whole from the
  cell the point is in.
- Content, not an eraser (the owner, 2026-12-07): a white run (lasso.rs `stroke_white_cells`: white ink with the cell
  variant, not a floor marker) is an erase stroke on the page but content everywhere a stroke's part is asked
  (`stroke_is_content`: ink and white runs). The lasso selects one by its spine as it selects ink, the live preview
  too, so a fresh lasso around a placed piece takes all of it, white base and white cells with the grays; it is never
  carried as erasing with other selected ink (`lasso_carried`), and hides no ink from the lasso's judgement
  (`Erasers` leaves it out), so ink under a piece is covered, not erased, and a move shows it again where the piece
  was. Selected, it is a member of the selection (`sel_member`) and goes on no floor (`lasso_lift`), so it paints
  white wherever the piece lands; Copy, Cut, Paste, Save sticker, the turns and a resize take it with the piece.
  Compaction (page.rs `page_droppable`) never leaves one out, nor ink a white run covers (`cells_over`), and an
  eraser over a white run is judged where it paints over the lines too. The stroke eraser takes a white run it
  touches as it takes ink (editor.rs `erase_segment`), so erasing a piece takes all of it: a white run shows where
  its cells would in black (`own_ink_shows` judges a black stand-in, as white over white paper shows no difference),
  so a part plain erasing took away is not there to touch, and the white runs a sweep takes off still hide, for the
  rest of that sweep, the ink they covered when it began (`cover_taken`), so the ink under a piece stays when the
  piece goes. Plain white ink and the erasers keep their rules (never selected alone, carried after selected ink,
  never taken by the stroke eraser).
- The lasso: the exact-area lasso takes a cell stroke whole (`stroke_cuttable`), white runs too (judged as the
  whole-strokes lasso judges them); Apply pen changes its gray alone
  (`cells_restyled`: the pen's darkest gray, `brush_pen_level`, 1 to 15; white runs skipped), its cells keeping their
  size; a resize steps in whole cells (`cells_scale`: the box's scale taken to the nearest k with n x k a whole number
  of steps, at least one step and at most 19; a paste scaled down to fit takes the largest that fits), and a
  selection of cell strokes of different sizes refuses the handles with a toast (no one scale keeps both on the grid).
- The editor (pixelart.rs `PixelEd`, the editor's `pix`): a sheet over the whole screen, hosted as the From a file...
  picker is (`with_modal` in compose, the event, the tick, the probes), so there is no new screen and no leaving the
  editor. Upright: the title row with the grid's size, the size chips (16, 32, 64, Custom) with Undo, Redo and New,
  the grid as large as fits, the tools (Pencil, Eraser, Fill, Picker), the 16 swatches (white first, black last, the
  eraser separate) and Close, Save sticker, Place. Sideways: the grid at the left, the rest in a column at the right.
  It fits 1860 x 2480 and 1404 x 1872 both ways. The pencil paints a cell for each sample and walks the cells between
  two (8-connected), so a fast drag leaves no gap; the pen's eraser end empties cells whatever the tool; fill floods
  the 4-connected cells of one value; the picker takes a cell's value and goes back to the pencil. Only the pen
  paints (2.4, the owner on 2.4.0-beta.1: "palm rejection or just off for hand inputs"; pixelart.rs `pointer_in`): a
  finger or a palm on the grid paints, erases, fills and picks nothing, as a finger never inks a notebook page. A
  finger taps the controls, unless the panel calls it palm-sized (TOUCH_F_BROAD, at its down or on a move), it came
  down while the pen is in range or under PEN_HAND_MS (700 ms) after its last sign, the later of its stroke's lift and
  its leaving range (`pen_hand`: the writing hand; the owner on 2.4.0-beta.1, Place "accidentally pressed FREQUENTLY"
  by the palm lifting off the last stroke), the pen came in range before it lifted, or the touch layer cancels it;
  while the pen's contact is down a hand's contacts change nothing of it (`press_pen`). TOUCH_F_BROAD is never set on
  the devices (nothing calls touchgest_set_palm_major), so the pen's range and the time are the guard. 700 ms: the
  pen leaves range within a few hundred ms of the lift and the heel of the hand comes off the glass in the same
  motion, right over the bottom row; the notebook's finger hold waits FHOLD_PEN_MS (500 ms) after the pen for the
  same hand, and the bottom row under the heel takes 200 ms more; a finger aimed at a control comes later than that.
  A finger's Place, Close and Clear must also come down and lift on the button without sliding (Press `moved`), so a
  palm sliding over one taps nothing; the pen's tap on any control always works. One gesture is one undo step (a copy
  of the grid), 100 kept.
  Custom chooses width and height apart, 8 to 128 (steps of 1 and 8), and a size change crops or pads around the
  centre, asking first ("Cells outside the new size will be lost.") when painted cells would go; it is one undo step.
- On the panel: painted cells are shown at once with fast (DU) refreshes of their rects, which show grays as black or
  white, and the rect they cover is refreshed clean (RefreshMode::Clean, never GL16) once the pen pauses, by the
  editor's own rule (`du_wear_tick`: SETTLE_NEAR_MS with the pen near, SETTLE_LEFT_MS once it has gone), never while
  a contact is down. No dithered preview.
- Out of the editor: Save sticker opens the same naming keyboard as a selection's (Stickers, above) on "Pixel art N"
  (the first free number, without regard to case), over the editor, which stays after Done or Cancel; Done writes the
  piece to the sticker library under the name typed, or "Pixel art N" (stickers.rs `sticker_write`). Place puts it on
  the open page at the view's centre
  (`sel_place_sticker`: Select mode, the paste's path, selected, one undo step), the editor closed. Either way the
  piece's box is all of its cells, white ones included (a sticker's box takes pixel art's white runs: stickers.rs
  `sticker_shows`), so a piece whose edge is white is centred on all of it, and white cells alone save. Both make the piece
  at the largest cell size whose piece fits 80% of the view each way (`pixel_fit_steps`); the piece lands fitted, no
  size is asked for first. A read-only page refuses Place (its toast) and keeps the editor; an empty grid places
  nothing.
- Nothing it holds is lost (2.4, the owner on 2.4.0-beta.1: "should someone spend 30 minutes on a sticker only to
  accidentally press "place" ... their progress will die"). The piece is a draft, root/pixel-draft.txt
  (docs/FORMAT.md, Pixel art draft; `pixel_draft_save`, `pixel_draft_read`), written atomically whenever the editor
  closes for any reason (Close, Back, Place: `pixel_close`), whenever Grimoire saves everything (editor.rs
  `pixel_keep` in `editor_save_now`, `editor_suspend`, `editor_leave`: quitting, the power button, sleep, leaving the
  screen; a stroke under way counts) and DRAFT_SAVE_MS (2 s) after a change with no contact down (`pixel_tick`), only
  when it changed. Read at the editor's first opening after a start. The editor opens on it every time: Place and
  Save sticker leave it as it is (a placed piece is both on the page and still in the editor), so a slip is undone
  on the page and the work goes on. The only way to empty it is Clear (the history row's third button, its broom: the
  grid emptied as one undo step), so a Clear by mistake is undone too while the editor is up. The undo
  steps are not written (up to 100 grids of 16 KB): after a restart the piece opens with none.
- Entry points: New pixel art in the Stickers sheet's header (left of the title in Gothic, which centres the title;
  right of the title beside Edit in Classic), hidden in Edit, so neither Rename's keyboard nor the delete question can
  meet it; and the bindable action `pixel` (Menus, its own row in the Buttons sheet). Back closes Custom's card, then
  the editor; other actions do nothing while it is open.
- Probes: `pixel.open`, `pixel.grid`, `pixel.cell.X.Y`, `pixel.count`, `pixel.tool`, `pixel.swatch`, `pixel.undo`,
  `pixel.redo`, `pixel.card`, `pixel.custom`, `pixel.worn`, `pixel.draft` (docs/SIM.md).

## The safe loader and the PDF import (2.1.0-beta.2, lane L5)

PDFs are untrusted, and Grimoire runs as root, so no process that writes files parses one. The import is three
processes: the UI (queues, shows the notice, and never parses a PDF: it reads the first and the last KiB of a file
the scan found, to see that it is whole, and, in the picker, up to twelve 1 KiB samples for the book key, which it
hashes), the writer (a
background job child: opens the file through `fsview`'s walk, owns the work folder, validates every record
and writes the files) and the worker, a fresh exec of the same binary (`grimoire --work pdf ...`, taken
before any UI start-up) that inherits nothing: descriptors 0 to 5 only (0 to 2 on /dev/null, 3 the PDF, read
only, 4 the pipe to the writer, 5 the pipe from it). On the Kindle the worker takes these steps in order, and a
failed step sends `E sandbox <step>` and exits before a byte of the PDF is read: oom_score_adj 1000,
no network or System V IPC (unshare), chroot into an empty directory on /tmp (checked to be tmpfs), the uid
and gid 62001 (checked unused), no new privileges and not dumpable, the parent-death signal, the limits
(`RLIMIT_NOFILE` 0, `NPROC` 0, `FSIZE` 0, `CORE` 0, `AS`, `CPU`) and a seccomp allow-list (read, write, the
mmap family with mprotect and madvise, brk, futex, clock_gettime, rt_sigreturn, exit and exit_group), in which
futex passes only as a private wait, wake or wait-bitset and mmap and mprotect only for a mapping not asked
executable. Any other call traps into a reporter, but for the few that answer ENOSYS instead (the time64 calls
musl tries first on the 32-bit ARM, and gettid). Before the `S 1` of its handshake the worker makes one allowed
call of each of the three kinds, so a kernel that does not show the filter their arguments ends the worker
there. A refused
step, or a worker that cannot be started, marks nothing and counts no try; the session then imports no more PDFs
(a later slice keeps the pages it made, for the next start). The handshake is two lines, the build and `S 1` (the
steps are in place; `S 0` is a build without them, macOS); where the sandbox is required the writers take only
`S 1`, and a worker is started only with descriptors 0 to 5 in place. The writer ignores SIGPIPE, and reads a worker's last
records after a send that failed. The page watchdog runs on CLOCK_MONOTONIC (a sleep does not count); a page
whose wait the Kindle slept through and that then stalls is tried again once without a strike. Off the Kindle a
failed step refuses nothing unless the writer requires the sandbox (GRIMOIRE_SANDBOX=require: on Linux it then makes
the worker's jail, and a worker given a jail holds every step, as on the Kindle). macOS has none of the steps (plain
process isolation); a Linux build that does not require the sandbox still takes the steps that work without root (no
new privileges, the limits and the allow-list among them) and has no chroot. A platform kept in another crate whose
system runs a Linux kernel under another name builds the steps with the `linux-kernel` feature (PORTING.md): its
worker holds the steps that need no root as a required sandbox does, leaves out namespaces, chroot and uid unless
its writer requires the whole sandbox, and says `S 2`, a word only such a build takes and only where the whole
sandbox is not required, so that `S 1` stays the word of the whole set of steps; its address-space limit starts from
what the worker held before its first step when that is larger than the image, and prctl answers ENOSYS there. The worker's records are text lines of
a fixed grammar plus pixel bands, parsed strictly (`pdfwork.rs`). The writer ends a worker whose record lines pass
4 MiB (`RECORDS_MAX_BYTES`: counted for each worker, the pixels and the handshake's two lines apart), and a job is
many workers: a fresh one for each slice, and after each one that died or stalled. Only the first comes near the
cap, with the links and the names; the others send the page count, a line a band and a line a page. Every
number the device spike (S1) sets is in the one table `sandbox::s1`, marked "set by S1". The notebook, its
slices, marks and colour rule are in FORMAT.md, "Imports: PDFs". Two rules hold the import together (the fix round
of 2026-11-09): whether a file may be moved is decided by where it lies (`pdfimport::in_import`), never by a mark;
and the state never names a picture the saved index does not (the index is saved first; a resume checks the files
and makes again what is gone). Only an import's child keeps the import lock's descriptor (`bgjob::child_setup`),
so a compaction or a mirror that starts as the last import ends never holds it; a pick that met a lock held
elsewhere is queued by the first scan that takes it afresh, and the tick tries the lock every 10 s while a
previous run's detached import holds it. The lock is a plain file at its own name (`pdfimport::lock_take`): it
is opened without following a link (`O_NOFOLLOW`, and `O_NONBLOCK` as the other lock files), must be a regular
file with one name, and once locked must still be the file at its name (`lock_is_at`), else the lock is asked
for once more and then given up. What else is found at the name is never removed and never followed. Only
`EWOULDBLOCK` means another process imports, and only then does a pick wait; a lock that cannot be taken for
any other reason refuses a pick with the message for a file that cannot be imported, and leaves no mark. A third
rule joined the two above in the hardening round of 2026-11: a file's path is kept in its mark and state as it
is, and a path those files cannot hold (a line break in a name, `pdfimport::name_storable`) is refused where it
comes in: the scan, the picker's rows, a pick, the job. `in_import` asks the folder itself where a path spells
`import` in another case (`pdfimport::under_import`), and the scan's first look at a PDF opens it through the
same walk as the job and reads only the file it listed (`read_ends`). The job reads its PDF through the file it
opened, and a file of `import/` is moved to `done/` by its name, so the name is looked at once more just before
the move (`finish_pdf`): it must still hold the file that was read (the lock's own test of a name against an
open file, and the size and time the file was opened with), else nothing moves, nothing is marked done, and
the next scan takes what is at the name; the try stays counted, so this cannot repeat without end, as long as the
scan's listing and the open file agree on the file's size and time (the tries are counted under the size and time
of the file the import has open, and the scan asks for them under the size and time its listing gives: a storage
on which the two differ would see the file taken again at every scan). After the third such try the file waits,
and the Import place's row then reads "Couldn't import PDF (see grimoire.log)." although its notebook exists
(FORMAT.md, "Imports: PDFs"). The record a notebook keeps of its file takes its key and its hash from the one
file the last slice has open.

The links and names (lane L6) come out of the same worker. After the page count the writer sends `LINKS <w> <h>`;
the worker walks the annotations of every page (`pdfwork.rs`, module `links`), resolves each destination to a
page (an explicit one by the page's object id, a named one through the name tree and the `/Dests` dictionary,
read once and only when a link first names one, under the walk caps), maps the rectangle or quads through the
transform the page was drawn with (`page_fit`, shared with the renderer so the box lands on what it covers), and
answers `L`, `Q`, `O` and `F` records. The writer checks each one (`Collected::take`: pages inside the PDF,
coordinates inside bounds, a quad only after its link, one name a page), keeps them in the work folder, and the
last slice's commit puts them through `pdflinks_fill` and `pdflinks_water` into `doclinks.ini`, and the outline
into `nav.ini`. A worker that fails in the walk costs the notebook its links, not its pages.
Pictures (lane L7) go through the same worker as a second kind (`grimoire --work pic ...`, `picwork.rs`): the
templates, photos and picture-folder pages come from outside Grimoire, so the writer reads their bytes (it hashes
them, never parses them) and sends them down fd 5 one picture at a time (`C` a header check, `D` a decode, each a
line then the bytes). The worker runs the very code the writer ran before (`bgimage.rs`: the header check, the
decode within the 256 MiB budget, the EXIF turn for a photo, the fit onto the notebook's page) and answers with
the source's size and the page picture, which the writer checks (the page's size, 1 or 3 channels, the source's
bounds) before it writes a file. One worker serves up to 32 pictures (`s1::PICTURE_SLICE`), so a 2000-picture
folder costs about 63 execs. A worker that dies or stalls on a picture twice in a row ends that picture alone: a
template or photo is marked `.bad`, a folder's import counts one try of its three; a worker killed by the seccomp
filter ends its picture so at once (never a reason to decode in the writer, which would hand a compromised
worker's picture to a root process). When no worker can be had at all (a sandbox step failed before a byte was
read, the exec did not start, the handshake failed), pictures fail closed wherever the sandbox is required (the
owner's ruling of 2026-11-10, replacing D21's picture fallback; `sandbox::sandbox_required`: the Kindle always,
elsewhere GRIMOIRE_SANDBOX=require): no picture is decoded in the writer, the pool answers `PicOut::NoWorker`, a
template or photo is not ready yet (no `.bad`: the next scan makes its preview, and a notebook's picture is made
when the template is picked again), and a picture folder's import ends with its try taken back
(`import/.attempts` unchanged), so every later scan takes it again. Where the sandbox is not required (the Mac,
the simulator, tests) a picture no worker was given still decodes in the writer, as in 2.0. Either way the log
says so once a process, with the reason, and a picture a worker was given is never decoded in the writer.
`sandbox::session_broken()` is the flag the PDF import also reads. KOReader's own page PNGs and Grimoire's own
`bg/` pictures are still decoded by the UI, as they come from KOReader's encoder and from Grimoire. The UI never
checks a template or photo itself: one with no preview yet waits for the previews job (`install_picture`, the
fix round's M13).

Packages' pictures (2.3, issue #236) go through that worker too: an installed app's bundled `.ico` and the Package
Store's catalog icons and screenshots, which come from a package or from the network. The picture worker takes one
more command for them, `T <what> <max> <len>`, and answers with a small gray picture: an `.ico`'s best small entry
(`picwork/icofile.rs` reads its directory and its BMP entries, and has stb_image decode a PNG entry, as it decodes
every other picture there: 8 bits a channel, no palette; a module private to `picwork.rs`, which only
the worker's side calls), a PNG, JPEG or PNM picture as `D` decodes one, or either, the `.ico` first; one over `max`
px a side comes back fitted inside max x max. The writer's side, `PicPool::small`, takes one channel, a size within
the side it asked at and never larger than the source, and exactly w x h bytes. **A small picture is never decoded
in the writer**, on any build and by any pool: with no worker to be had it waits. "Packages' pictures", below, has
the job, the cache and the screens.

The same PDF again fills its notebook (2.2): where slice 0 would say "PDF already imported." because a notebook is
the PDF's (by its file record, or by the book key for a notebook that has none: an earlier version's, or
KOReader's), it asks that notebook what it lacks (`pdfimport::fill_plan`: the book's page count its `source.ini`
page lines carry, and the book pages no page of its list holds) and, when it lacks pages, goes on as an import of
those pages alone, drawn at the notebook's own page size by the same writer, worker and per-page isolation. The
probe is the guard on the key: a PDF whose page count is not the notebook's is a notebook of its own, never a
fill, and the links are read at the size of the pages they will be on only after that is decided. The writer never
writes the notebook: its last slice checks the file and says the pages are made, and the UI process puts them in
(`pdfimport::fill_tick`), as KOReader's book job adds its pages, so the commit is one more thing the UI does in
turn and never meets another writer of that notebook. It begins only with the Library in front and at rest (so no
notebook is open in the editor and no dialog is half way), no book job running (one that waits on a PDF import,
below, writes no notebook, and lets the fill go in) and no background job on that notebook (`bg_notebook_busy`),
and runs over a few ticks with the input held (pen and touch, keys and controller
buttons, the Live view's keys; what still acts, the power button, a turn of the device or a keyboard coming or
going, writes no notebook) and the book's notice showing how far it got; no background job on that notebook starts
until it ends (`pdfimport::fill_holds`, read by `next_job`). Each tick reads again what it writes and writes each
file whole, so even a write that slipped in between two ticks would stay. A notebook renamed, moved or deleted
while the pages were made (a hash of its name and folder taken as
the fill is decided, and the notebook read again), or one that no longer holds the PDF's key, is not filled: the
PDF stays in `import/` for the next scan, which takes it as the file it is. The child that finishes the queue after
Grimoire closes runs the same slices, so it never commits either: a fill it finishes waits for the next start. The
commit takes the page ids first (reserved in `notebook.ini`, then kept in the state), then the pictures (shared by
content with the notebook's, the index saved first), the page files and `bg/pages.ini`, `source.ini`, and
`notebook.ini`, which lists the pages in book order (`annotate_insert_at`, KOReader's route's rule); before that
write the notebook shows nothing new. The links and names come after it, for the pages the fill added only: the
PDF's links that start or end on one of them, through the same fill with the notebook's own counted
(`pdflinks_fill` with the user's links' seeds as taken, the 2 px rule against its document links, the water level
trimming only what the fill adds: `pdflinks_water_keeping`), and the outline's names for them. A link between two
pages the notebook had is never added (the app cannot remove a document link), so deleting the pages a fill added
takes everything it wrote. The state says `stage=2` once the commit begins, and from then on the next start
finishes it from the work folder alone with the same page ids, whatever became of the PDF, so a commit cut off at
any step ends with the notebook filled (three cuts in a row end it, as three stops end an import's slices); one
more background slice then files the PDF. A fill stopped or failed before its commit leaves the notebook as it
was. KOReader's Open this book is never held up by a fill: its job runs and the book opens on the reader's page
as without one, and the fill goes in after, once the notebook is closed. A copy of the PDF dropped meanwhile waits
for the first, as any copy does, and then finds every page there. A fill's state is `pdf-fill.ini`, a name earlier
versions never read: they remove the folder as a cut-off import's, so none of them ever takes a fill for an import
of a notebook of its own.

KOReader hands a PDF over by its path (2.2, issue #142): to a launcher whose Capabilities line says `pdf`, the
plugin's Open this book writes `import/.book/request.ini` version 2 naming the PDF it has open (`file=`) and draws
nothing; the launcher's line is what keeps a newer plugin from sending one to an older Grimoire, whose `book_parse`
refuses any version but 1. Grimoire never trusts the request: `book_parse` reads version 2 strictly (the version
said by `version=2` alone, every key once at most, one `file=` line taken whole, absolute, UTF-8 and with no
control character), and the book job's start takes it through the storage walk as the picker does
(`FsStorage::open_file` with the pick's zones: inside the storage root, no link followed, the root's device, none of
Grimoire's own folders, a plain file opened without waiting) and gives the PDF to `pdf_import_queue` as a pick.
From there it is the import's: the same job, sandboxed worker, key, file record and fill rules, read in place, so a
notebook KOReader made through version 1 is filled by its key (only the pages it lacks, its own pages untouched, no
record given) and a book opened before 2.2 holds KOReader's gray pages beside the import's colour ones (the owner
accepted a book holding both: issue #142). The start's open is an early, exact refusal and nothing more: the import
opens the file again by itself (every open the same walk), so the notebook is chosen from the import's open alone,
by the record rule above (`key_match`), and the import says which: a new notebook is its job's id, a fill names its
notebook, and "already imported" carries the notebook's id in the shared result record (`already_notebook`, checked
to be a notebook before it is used; a fill's commit that finds every page there names the fill's). The book job
never works the choice out again from a key or a size of its own, so a file that takes the name between the start
and the import is imported as the file it is, and an edited copy with the key and the size of the original still
opens its own notebook.

The book job (`annotate.rs`, `step_pdf`) writes nothing itself and holds nothing (`BookStatus.pdf`; app.rs's
`book_holds` is true for a version 1 job alone). The import runs as a dropped PDF's does, with its own notice and the
Library usable, because nothing it writes can be reached meanwhile: a new notebook is renamed into place whole by the
import's job, a fill's commit holds the input itself for its few ticks, and the editor refuses a notebook that is
being filled. Holding the input for the whole import, as version 1 does for its few seconds, would also turn any wait
into a lock: a fill's commit waits for the Library to be at rest, What's new opens by itself on the first start after
an update, and a held Dismiss could then never close it. For the same reason nothing bounds the wait: behind another
import (an earlier run's, which holds the import lock, or others queued ahead: `BookStatus.waits`) the PDF queues as a
picked PDF does, with the picker's toast for it. The job follows the import through the end the app gives it
(`book_pdf_end`: the import's job end for its PDF, or the fill's commit, which `fill_tick` begins by its own rules)
and names the notebook made, filled or found whole and the page of it that holds the reader's book page (by the count
the notebook's pages name, when the two engines count differently). `book_tick` then decides by where the user is.
Still on the Library (`BookStatus.left` is set once the screen has been anything else since the hand-over) with its
cards in front (`library_cards_in_front`: no sheet, no Files, no Graph): the notebook opens at that page, with version
1's toasts, a finger resting on the Library or not (the end waits for nothing the user does). Otherwise nothing opens:
the import's own done toast shows (`pdf_import_said`, which says it here even with the new card on the Library in
front: it is the one word the user gets of the book they asked for), and the page is kept as the one the notebook
opens at (`book_pdf_keep_page`: `last_page` alone, and never for the notebook the editor has open). An end that comes
while the Kindle sleeps or a fill's pages go in is taken after. An import that fails fails the book, and says the
import's own toast ("PDF needs a password.", "PDF too big: over N MB." and the others of `pdf_import_told`); a request
that ends before any import (it does not read, or the walk refuses its path) says the book's. An import that is
neither queued, waiting for the lock nor going in, and told nothing, for 3 s (a fill whose notebook changed meanwhile)
ends on the notebook that fill was for (`fill_target`, noted while its pages waited), as it is.

The plugin sends version 2 only for what Grimoire takes, so that a book that opened before 2.2 never fails where
KOReader could have drawn it: there is no way back to version 1 once Grimoire has the request. It keeps version 1
for DjVu, comics and XPS; for a PDF at a path the walk refuses (`pathRefused` applies fsview's rules to the path as
written, and asks the storage for links on the way and for the device); for a PDF over the import's 512 MiB; for a
PDF whose file no longer has the key KOReader keeps for the book (its notebook is found by KOReader's key, the
import would key it by the file's, and the two would part); and for a PDF that needs a password, which it asks of a
MuPDF document of its own: MuPDF answers by trying the empty password, which would make the reader's document
forget the one it was given. That question's calls are all guarded, so a KOReader whose MuPDF has other names
cannot be stopped by it; a question that fails is logged, and the PDF goes by its path.

## Your own fonts (2.1.0-beta.2, lane L10)

A font file someone copied into `grimoire/fonts` is untrusted, and stb_truetype, which draws the embedded
fonts, says of itself that it does no range checking of the offsets it finds in a file. So stb never opens
such a file, and the rule is: **the UI process never parses a font that has not passed the check for exactly
its bytes.** Four parts keep it (`fontcheck.rs`, `userfonts.rs`, `font.rs`):

- **The safe face.** skrifa (no unsafe code; the parser hayro already brings, pinned to the same version) reads
  the tables. Each glyph's outline comes out unscaled, in font units, as stb's own vertex list, through a pen
  that applies the caps: 4,096 points a glyph, every point within 4 line heights of the origin and the box no
  larger, 256 KB of draw memory. `stbtt_Rasterize`, stb's rasterizer and nothing else of stb, draws it at the
  scale the size asks. For a TrueType font at its default location the vertex list is the very one stb's own
  parser makes (contours started as stb starts them, implied points rounded down as stb rounds them, the same
  closing line), so the bitmap is stb's own, byte for byte, size and offsets too: `font.rs`'s test checks it
  on every glyph of every embedded text file at five sizes (Terminess's icons apart: some are built of scaled
  components, where stb's parser cuts a coordinate short, and they never go this road). The check and the UI
  draw through the same functions, and outlines do not depend on the size, so what the check drew is what the
  UI draws.
- **The check** runs in the safe loader's worker as a third kind (`grimoire --work font ...`), one font a unit,
  its bytes sent down fd 5. It refuses a WOFF or WOFF2 file, a file skrifa does not read, a font with no
  Unicode cmap or a symbol one, and one that lacks a printable ASCII character. It takes the font's line
  (ascent and descent) unless that is more than half again as far as, or less than two thirds of, what the
  capitals, digits, tall letters and accented capitals reach above and g j p q y and the cedillas below: then
  what they reach. It requires ink inside the line box for A to Z, a to z and 0 to 9, at the smallest and the
  largest size the UI draws a custom font at (8 and 160 px of line: outside them a glyph comes from Terminess).
  Then it walks every glyph that `Charmap::map` finds for a character the cmap lists (the UI's own question: a walk of
  the cmap's groups could name another glyph where groups overlap), at each location the UI uses (the default, and the bold's when the
  font has a weight axis that reaches 100 above its default: 700, or its heaviest), outlining under the caps
  and drawing at both sizes; a glyph that fails is listed and comes from Terminess, and more than one in a
  hundred is "Unreadable font.". The walk goes through the faces the UI itself will make (`SafeFace`, the
  regular and the bold by the axis) and by the calls the UI makes at a glyph's first use (the face's lookup,
  its outline, the rasterizer at 160 px), and times each such draw in the worker's CPU time against a glyph
  limit (`s1::FONT_GLYPH_CPU_MS`, 20 ms, a placeholder until the Scribe's figures are in; a build that is
  not the Kindle's takes 5 s). A draw over the limit is measured again, up to three times in all, and the
  smallest counts; one that came out over four times the limit is not measured again. A glyph over the
  limit that is no letter or digit is listed with the ones that fail and comes from Terminess; a letter or
  a digit over it, or more listed glyphs than one in a hundred when the ones that fail are not that many by
  themselves, makes the font one that takes too long. The glyphs listed can
  therefore differ between two checks of one file when a glyph's draw is near the limit. The writer counts
  the listed glyphs across slices. It works in slices of 20 s of its own CPU time
  (`s1::FONT_SLICE_CPU_SECS`), each a fresh worker that gets the bytes again and goes on from the glyph
  index the last reached, 10 minutes in all; a worker silent for 30 s is killed and counts as out of time
  too. A check that runs out of time, or finds the font one that takes too long, rests on a measured time,
  so it is not taken on one reading: a first such check writes no verdict, the file is checked once more, a
  minute or more later, and only a check that ends the way an earlier check of the same bytes did is "Took
  too long to read.". The mark `<key>.slow` says how the earlier checks ended and of which bytes, under the
  verdict's number: one check out of time and one that found slow glyphs are not two that agree, and a mark
  of another number (an earlier version's) is no mark. It settles the
  font's scale (capitals as tall as Terminess's, 0.592 of the line, between 0.85 and 1.25, then lowered a
  hundredth at a time until 95 of 100 of Grimoire's strings, in every language, are no wider than Terminess
  draws them, measured as `font.rs` measures: advances only), says which languages need letters the font
  lacks, and draws the preview: the family's name in the font. Its records are text lines of a fixed grammar
  and the preview's pixels; the writer validates every number.
- **The writer** (`BgKind::FontCheck`, one job for every unchecked file, each read whole through `fsview`'s
  walk) writes `<key>.checking` before a font and the verdict `<key>.font` with the preview after it
  (FORMAT.md, "Your own fonts"). The verdict goes where the build keeps verdicts (`VerdictDir` in
  `userfonts.rs`; so from the verdicts numbered 2 on): on the Kindle a folder of Grimoire's own outside the data root, `/var/local/grimoire`,
  with a folder for each data root; in a build that names no such folder (`GRIMOIRE_STATE` unset), the
  cache, as before. The own folder is walked name by name, by descriptor, from its parent: each name is
  made by the job with mode 0700 when missing (the own folder itself by the first check of a run alone),
  opened without following a link, and must be a folder of the
  app's user that no one else can write; verdicts are read and written from that descriptor. Grimoire relies
  on the parent (`/var/local` on the Kindle) only to hold the own folder's name: it tests the folder it opens
  at every open, and never trusts the parent's owner or mode. When the entry at the own folder's name is not
  Grimoire's own, the first check of a run moves it aside within the parent, to
  `grimoire.not-own-<seconds>-<pid>`, and makes the folder afresh, at most once a run: the UI, which forks a
  process for each check, gives the first check of a run alone leave to make the own folder or make it
  afresh, from its own memory, never from a file. The entry is renamed by its name, from the parent's
  descriptor, as it stands, by a rename that never replaces an entry, and is never followed, opened, read,
  listed or deleted; its kind, owner and mode, as looked at just before the rename, are logged (an entry
  another writer of the parent puts at the name in between is the one moved, and is left as it is too).
  Every font is then checked once more, as after
  `rm -r /var/local/grimoire`. The folders below the own folder are its own, which no one else can write, and
  are never moved. When the own folder cannot be used (the move failed, say, the fresh folder is not
  Grimoire's own either, or, after the first check of a run, it is gone or not Grimoire's own), its file
  system has too little room, or it takes no write (the job writes and removes a small
  file there before a font's check), the job ends with status 6 before any worker starts: nothing is
  marked, and the session checks no more fonts (the ones that have their verdicts go on loading). The previews and the marks stay in the cache, and a verdict counts only with its companion
  there (a pass with its preview, a refusal with `<key>.no`), so deleting `fonts/.cache` has every font
  checked again wherever the verdicts are. A worker that dies on a font leaves `<key>.bad` and the others go on; a job
  that itself dies has its `.checking` mark turned into `.bad` by the UI, which queues the rest again. A
  sandbox step that fails, or a worker that cannot start, marks nothing: the job ends with status 4 and the
  session checks no more fonts. A file still being copied (under 5 s old, or changed between two looks 2 s
  apart) waits: status 3, and the Font sheet looks again.
- **The UI** lists the folder without opening a font (the rows are the check's previews), and loads one only
  with a passing verdict, read from where verdicts are kept and with its preview in the cache, whose `hash`
  is the SHA-256 (`sha256.rs`) of the bytes it just read; another file under the same
  name, size and time is checked again (`recheck:<key>`). It holds at most 32 MB of font files (the Bold file
  gives way to overprint first), loads none under 100 MB of available memory, and none in Gothic. `font.rs`
  keeps four face slots after the embedded files (the font in use and its bold, the Font sheet's sample and
  its bold); a glyph's cache slot names its face, a cache now capped at 4 MB of bitmaps. `layout` draws a
  custom face's own glyph when the font has it, it passed, and the size is one the check drew; everything
  else, ASCII too, is borrowed from Terminess and then DotGothic16 as a family's missing glyphs are. Kana and
  kanji of a custom font are drawn at the size whose em is DotGothic16's (0.691 of the line), so Japanese takes
  the room it takes today. A custom font has no kerning (skrifa has no kerning API). Bold is `font_bold=`
  when it names a file, else the font's weight axis, else the Bold file of its family in the same folder, else
  overprint.
- **The crash guard** (`grimoire/.font-inuse`): a font's mark is armed before its first use in a session and
  taken away by the first present after a custom face drew a glyph (`userfonts_screen_drawn`, called at the end
  of `app_flush`). An armed mark found at a start is a strike: one, and that start does not load the font; the
  start after tries once more; two, and it stays out until the file changes. The Font sheet draws its own
  words in Terminess while a custom font is in use (`font_with_family`, which sets a custom font aside), so a
  bad pick can always be undone, and deleting the file over USB brings Terminess back ("File missing.").

The share pages never serve a custom font (the browser gets Terminess), and nothing in a notebook, a PDF or a
picture changes with one. grimoire.log never names a font file or a family.

Tests: `test_fontcheck.rs` (real workers: good TrueType, variable and CFF fonts; the malformed-font corpus of
`rust/tests/fontfix`: truncations, a cmap past the end, composites that include each other, CFF subroutines past the
format's depth, a symbol cmap, a web font, letters that draw nothing, wild glyphs, a line ten ems tall, random
byte flips; a killed worker leaves `.bad`; a hung one is slow; slices come to one slice's verdict; a replaced
file is checked again; the listing; a file still being copied waits; 20,000 glyphs; the glyph limit, by a test
charge and never by a real clock; the mark of a first try), `test_sec_font_verdict.rs` (where verdicts are
kept, and what a folder that cannot keep them comes to), `test_fontguard.rs` (the
guard start by start, with the app killed at a custom font's first glyph), `font.rs` (stb's bitmaps byte for
byte; a custom font draws as the same file embedded; the cache's cap), `fontcheck.rs` and `userfonts.rs` (the
verdict and guard files read strictly; the strike rules), `test_sandbox_linux.rs` (the check in the real
sandbox, as root in CI), and the scenarios `y_fonts_own_1_sheet`, `y_fonts_own_2_missing`, `z_fonts_own_kept`.

## The file picker (2.1.0-beta.2, lane L8)

`browser.rs` is the picker, `fsview.rs` everything it touches. Library > New notebook > From a file... opens it
over the sheet (the sheet stays under it: Cancel at the picker's root and Esc come back to it), hosted by the
Library as a mode the way it hosts the Graph (`LibraryState.files`; its events, ticks, keys, redraws and probes
are routed in `library.rs` as the Graph's are, and two fingers down does nothing in it).

- **The one exception to "a tap acts".** A tap on a PDF opens its card (the popout's place, `popout_place`),
  and the card's Import as notebook is the second tap: an import can be 400 pages, and the card is the
  confirmation. A folder's tap enters it; its card (a hold of `HOLD_MS`, or its `...`) offers Open and Import
  %d pictures as notebook. A contact outside a card closes it at the lift and does nothing else, and the lift
  after a hold never acts.
- **Places.** Import (`grimoire/import`), Documents (`documents`), Downloads and All storage (the root), each
  but All storage with its real path as a second line, and the free space at the top. Rows are 150 px, paged, never scrolled; the
  keys are Left and Right (Up and Down unbound), Esc goes up and cancels at the root. The picker lists folders
  and PDFs only (the picture pick of 2.2, folders and pictures: issue #146), by `name_cmp`, folders first.
- **Read only outside Documents and Grimoire's folders (D26).** Files writes in two places only: what is inside
  Grimoire's folders for the user's files, and (2.4, issue #484) what is inside the Kindle's `documents` folder, at
  any depth, which it renames, moves to Grimoire's trash and puts back ("Files' storage writes", below). It never
  writes `documents` itself nor the Kindle's `dictionaries` and `Downloads` in it (by name, in any case: their
  contents may be), never changes what a file there holds (a text note opened from documents is read only), never
  reaches Grimoire's notebooks, PDF copies or trash through documents, and never renames or trashes a folder that
  Grimoire's folder is inside. Documents is written on the Kindle's layout only: the Kindle's build, and off the
  Kindle while `GRIMOIRE_PLACE_DOCUMENTS` is unset (read once, as the storage opens). A port whose storage names its
  own Documents place keeps it, and `documents`, read only until the port decides. The rest of the storage stays
  read only: the Kindle and its reader keep their own folders where they look for them, and what Grimoire does not
  need to move it does not move. The Kindle's own library may still list a book deleted in Files until the Kindle next
  refreshes its library: Grimoire does not change the Kindle's catalog. Every listing, stat and open is fsview's
  walk: no link at any
  component, one device, `grimoire/notebooks`, `PDFs` and `trash` refused by identity (so a path cased otherwise
  on a case-insensitive storage cannot reach them), a listing of names and kinds only, read in slices of at most 20 ms a tick (a
  folder row's picture count is a walk of its own, up to 200 ms), the
  stats, picture counts and book keys of the rows on screen on idle ticks. The action checks the file again
  ("File changed. Try again."). The jobs that follow open the file through the same walk: a PDF is
  `pdfimport::pdf_import_queue`, a folder of pictures `bgwork_template::import_pick_queue` (marks in
  `import/.marks/`, the source never moved or written, each picture opened `O_NOFOLLOW`; a pick inside
  `grimoire/import` itself is filed in `import/done/` as a drop is, decided by where it lies).
- **Names (D28).** The notebook takes the file's name (a folder's, for pictures) unless a name was typed in the
  sheet (`new_name_typed`), and goes in the sheet's In: folder; the paper tiles do not apply.
- **The Import place** reads each row's status from the marks, the queue and the attempts
  (`pdfimport::import_status`, `bgwork_template::folder_failed`): the PDF rows' when the import's progress changes
  (looked at at most once a second), every row's every 5 s (a folder's lists the folder), and redraws only the rows
  that changed. The staying notice of an import stays off that place (`library_import_place_up`): its rows say it.
- **"has notes"** is the PDF's book key (KOReader's partial MD5, 12 reads of 1 KiB through the walk) and its size
  (one descriptor) compared with the keys the notebooks hold and the records of their files
  (`pdfimport::key_holders`: `source=`, else the book their `source.ini` names, else the key of its `file=` line;
  one small read a notebook, once for the picker's session). No file is read whole in the UI, so the row states
  what the key and the size can say (`pdfimport::key_match`), and the card has three cases. A notebook holds the
  key with a record of the file's size: "has notes", and the card offers Open its notebook and Import as
  notebook (the import reads the whole file and gives the exact answer: "PDF already imported." for that very
  file, a notebook of its own for another). A notebook holds the key with no record (one made before the
  records, or from KOReader): "has notes", Open its notebook, as before. Only notebooks whose records are of
  another size hold the key, or none does: no tag, Import as notebook.
- **Logs** carry counts and timings only ("files: listed N entries (M usable) in T ms"), never a name.

## Files' storage writes (2.2, issue #117)

`fsview.rs` writes since 2.2, inside Grimoire's folders for the user's files and (2.4, issue #484) inside the
Kindle's `documents` folder only, and `bgwork_copy.rs` copies into Grimoire's folders. Files' cards rename and delete, and its Trash place restores ("Files: rename, delete and restore (2.2,
issue #144)", below); the copy is called by a picture's Use as template and Use as photo, and by the Templates and
Photos sheets' From a file... tile (issue #146, "From a file... and Use as template" below).

- **Where it may write: an allow-list.** Only what is inside `grimoire/import`, `templates`, `photos`,
  `fonts`, `stickers` (the sticker library, #403) and `notes` (the text notes, #405; `FsStorage::write_zone`), never
  the folder itself and never `import/done` itself (what is inside it may be); never a dot-name, nor any other place
  the zones refuse, nor the rest of the storage (read-only, D26).
  Since 2.4 (issue #484) one more zone, `documents` (`FsStorage::documents_zone`): what is inside the Kindle's
  `documents` folder at any depth, never `documents` itself nor `documents/dictionaries` and `documents/Downloads`
  (`KINDLE_KEPT`, in any case: what is inside them may be), so no folder takes one of their names either; a file at
  one of those names is refused too, and its card says the Kindle uses it. The zone exists on the Kindle's layout
  only (`FsStorage::kindle_docs`, `kindle_documents`: off the Kindle, `GRIMOIRE_PLACE_DOCUMENTS` unset when the
  storage opens), as does the Kindle folders' card line (`FsStorage::kindle_folder`). The listing zones (`zone_of`)
  are as before; only the allow-list grew. Grimoire's folder, what is inside it and every folder it is inside are
  out of the zone by name (`related`). A path in `documents` is walked with Grimoire's own folders refused by
  identity (`FsStorage::own`: Grimoire's folder, `notebooks`, `PDFs` and `trash`, by `st_dev` and `st_ino`), and
  the item itself is checked against them and against every folder Grimoire's folder is inside (`own_item`,
  `FsStorage::above`), so a folder of Grimoire's reached by another path (a bind mount, or another spelling of its
  name on a storage that takes two forms of an accented letter for one) is never renamed or trashed as a book;
  where Grimoire's folder is inside documents its own folders keep their own rules. A text note writes only in
  Grimoire's folders (`can_edit`, and Files opens a note with `editable`): in documents Files moves files, never
  what they hold. A folder that is a mount point or holds one is never moved to the trash (the mount points under
  it, from `/proc/self/mountinfo`, read at most 1 MiB, `mounts_under`), and Empty trash never reaches into a mount
  point inside the trash, whatever its device (`trash_mounts`); where the mount points cannot be read (the Mac), the
  device checks remain.
  A restore writes in one more place: a notebook's folder back into `grimoire/notebooks`, by its id, the folder
  known by its identity. Every path goes through the walk (no link at any component, one device), and the trash
  and the notebooks folder are checked by `st_dev` and `st_ino` against what `FsStorage::open` noted.
- **A book's sidecar** (2.4, issue #484). The Kindle's reader and KOReader keep what they know of a book (its
  place, its highlights) in a folder beside it named for its stem, `Name.sdr` beside `Name.pdf` (`sidecar_name`:
  the name before its last dot, then `.sdr`). Files never lists a `.sdr` (`part_refused`), so a book's sidecar
  moves with it, in every write zone (it is in the same folder, so no place is added): a file's Delete moves the
  sidecar into the same trash entry after the book, its name in the record (`with=`); Rename renames it to the new
  stem (through a temporary name when only the case changes on a storage that folds case); Restore puts it back at
  the stem the book went back under (" 2" included). The sidecar is one only when it is a folder, on the same
  device, not Grimoire's own, and no other entry of the folder has the stem (`Name.pdf` beside `Name.txt` share
  one, as KOReader keeps `metadata.<ext>.lua` per book in it): a shared one stays with the book left. The book is
  the act: when its sidecar cannot follow, the book still goes and the log says so. Rename where the new stem's
  sidecar is there already renames the book and leaves the sidecar its name (nothing is replaced). Rename is the
  book, then its sidecar, not one step: the log says the book went first ("a book took its new name: its sidecar
  follows"), so a sidecar a crash left at the old stem is known by the line that does not follow. A change of case
  only, on a storage that folds case, moves the sidecar through a dot-name of its own (`.New.sdr`), which no
  listing shows. Each move of a sidecar checks it again (`move_sidecar`): it is renamed, then looked at where it
  went, and anything swapped in at its name meanwhile (a link, another folder) goes back where it was; the book's
  act goes on. A restore puts the pair back together, at the first name free for both: a name whose sidecar name is
  taken in the folder (a lone sidecar of no book, which Files cannot list or free) is passed over as a taken name
  is ("Name 2.pdf" with "Name 2.sdr"). Only another writer between that look and the move, or a failure, parts them
  (`Restored::Parted`): the book is back, and the sidecar stays in the entry for that book as it came back, renamed
  there to the stem of the book's name and the record written anew under the book's new path (`park_sidecar`,
  `rewrite_record`: at a dot-name of the entry's, then renamed over the record). The entry is listed then by the
  sidecar's name (`trash_record` gives the record of what is left) and goes back beside that book only, at that
  name, once it is free; never at the old stem, beside a book that is not its own. When it cannot take that name in
  the entry, the record is written without `with=` and the entry restores nothing (Empty trash and Delete for good
  remove it). Files says nothing more than the book's toast; the entry left in the Trash place is the sign. An entry
  that still holds anything once its item is back keeps its record (told as Parted), so no entry is ever left
  without one. Cut off between the book and its sidecar (a crash), the book is in the trash and the sidecar where
  it was, and Restore puts the book back beside it (it moves the sidecar only when it is in the entry).
- **Never an overwrite.** Every rename is `renameat2(RENAME_NOREPLACE)` (by `syscall`, so no C library wrapper is
  needed). Where the storage refuses the flag or the kernel lacks the call (EINVAL, ENOSYS), and on the Mac, a
  look for the new name and then `renameat` would not do: Grimoire is not the only writer while it runs (files
  come over USB, and the copy job renames into the same folders). So the fallback reserves the new name first,
  atomically (`O_CREAT|O_EXCL|O_NOFOLLOW` for a file, `mkdirat` for a folder: each fails when anything is
  there), checks just before `renameat` that the name still holds its own reservation (the same device and
  inode, a file still empty; the kernel never renames over a folder that holds anything), renames over it, and
  on any failure removes the reservation only while it is still its own. Two writers never both win a name, so
  the copy job and a rename or restore into the same folder need no busy check between them: one takes the
  name, the other " 2" or Exists. What remains: a writer that opens the empty reserved file by its name in the
  moment between that last check and the rename loses what it wrote there, and a crash in that moment leaves an
  empty file or folder at the new name beside the item, which is untouched. Into the trash's own new folder (a
  random name, holding only the record) the fallback looks for the name only. The log says once a session when
  the storage refuses the flag; whether the Scribe's storage does is what docs/TESTING.md's check finds out. A
  rename that changes only the case, or that the storage says would land on the item itself (a storage that
  folds case), goes through a temporary name in the same folder, the new name numbered (" 2", " 3"...), and is
  undone if the second step fails. Cut off half way (a crash, or an undo that fails), the item is left in sight
  under that numbered name, never at a hidden one.
- **Check again before acting.** Rename and trash take the stat the listing had (`FsStat`) and refuse when the
  entry's device, inode, size or time differ (`Changed`, "File changed. Try again." on screen), or when an import
  holds it (`Busy`, "Importing now."): a PDF or a folder of pictures a queued or running import works on, what is
  inside it, or the folder a held PDF is in (`FsStorage::busy`, from the job table's paths, `bg_job_paths`, and
  the PDF import's own list); while a previous run's import still holds the lock, everything in `import/`. The
  same holds a template or photo picked for a page until the job that copies its picture into the notebook has
  ended (issue #144).
- **Names: one function**, `fsview_name_check(old, new, dir)`, the strictest of vfat and MTP (browser.md 8.8):
  not empty, at most 255 bytes, none of `/ \ : * ? " < > |`, no control character, no leading or trailing space,
  no trailing dot, no leading dot (a hidden name Files never lists), and a file keeps its extension in any case.
  It names the first rule broken (`NameRule`), so the screen can say which.
- **Never a hard delete outside the trash.** Trash is one rename into a new folder `trash/files-<YYYYMMDD-HHMMSS>-<4
  hex>/`, beside its record `.grimoire-trash` (`from=`, `time=`, and `with=` for a book's sidecar, 2.4), written with `O_CREAT|O_EXCL|O_NOFOLLOW` and synced
  before the rename; a failure removes both, so nothing is left. Cut off between the record and the rename (a crash),
  the item never left: the entry is listed with its record, and Restore removes it, as it does an empty `files-` folder
  (`Restored::Nothing`, the one case where it puts nothing back). Restore reads the record strictly (a plain file, 4 KiB
  at most, `O_NOFOLLOW|O_NONBLOCK`), puts the item back where it was when that folder is still there, allowed and not
  held by an import (a name taken gets " 2", " 3"...), else says why (`FolderGone`, `BadRecord`, `Refused`, `Busy`); a
  notebook goes back to `notebooks/<id>` from the name `store_delete` gives it or from a record naming that folder,
  refused while the id is taken. The only removals: the record and its emptied folder after a restore, and the Trash
  place's Empty trash ("Files: Empty trash", below). Pages in the trash are listed, never restored (their place was
  never kept). The trash is listed by `FsListing` in its slices and read by name alone (`fsview_trash_entries`, newest
  first by the time in each name); a row's record is read only for the rows on screen (`FsStorage::trash_record`).
  docs/FORMAT.md, The trash, has the names and the record.
- **The copy job, `BgKind::CopyFile = 10`** (`bgwork_copy.rs`; 9 is the file previews', below). The request
  (`copy_request`, UI thread) refuses a source in a place a pick never takes from (a name ending in a dot or a
  space among them: the walk refuses such a part, issue #160), one no longer the plain file listed, one whose name
  Files' Rename would not give a file in Grimoire's folders (`fsview_name_check`, as the copy keeps the source's
  name: said with that rule's words, issue #161), one bigger than its folder takes
  (`CopyTo::max_bytes`: the template job's own `TEMPLATE_MAX_BYTES`, 16 MB, for templates and photos, the font
  check's `FONT_FILE_MAX`, 24 MB, for fonts), one whose path does not fit a job's,
  and one that would leave less than the floor (100 MB after it, `fsview_room_for`; looked at last, since what can
  never be copied is refused whatever room there is), and queues the job as one the user waits on (id: the folder,
  `templates`, `photos` or `fonts`; path: the listed stat and the source's storage path, under 600 bytes). The job
  opens the source again through the walk, checks the name again, that it is the file listed, no bigger than its
  folder takes, and that
  there is room, writes `.grimoire-copy-<pid>.part` in the folder (made when missing), checks the source ended as
  listed, syncs, and renames with no replace to the source's name (" 2" when taken). Any failure removes the
  temporary file; one a killed copy left is removed by the next copy into that folder, unless its process still
  runs and has written it within the hour (after a restart its process id is often another process's). It ends 0,
  or 1 when the copy was not made, or with the number of a cause the screens have a sentence for (`CopyFail`, read
  back with `bg_last_exit()`): 2 too big for its folder, 3 no longer the file listed (changed, gone, or changed
  while it was read), 4 a name or a path too long in the folder. Its child's margin is 64 MiB (one 64 KiB buffer).
  The app's tick takes its end apart from the PDF mirror's (no "PDF saved").
- **Waits on the UI thread**: each sync of these writes (the record, the folders) is followed by `work_pump()`, as
  util's atomic write does between its steps, so the pens are read between waits of 15-25 ms each.
- **Logs** (no names, docs/KINDLE.md): the zone a rename, trash or restore acted in, a notebook's id, a copy's
  size and time, the reason a copy was refused, an errno when a call failed, and once a session the fallback.
- **Tests**: `fsview.rs`'s unit tests (the name rules, the trash's names, the record read strictly, what an import
  holds, a sidecar's name, the mount points of a mountinfo text), `bgjob.rs`'s (the jobs' paths), `bgwork_copy.rs`'s (the job's path), and
  `rust/tests/test_fsview_writes.rs` (every refusal of the allow-list, documents and its refusals with every check
  of the walk and Grimoire's folder inside documents, two levels deep and by another spelling of its name, documents
  read only with `GRIMOIRE_PLACE_DOCUMENTS` set, a book's sidecar through trash, restore, rename, a rename onto a
  sidecar there already, a shared one, a pair back at the first stem free for both, a restore parted by another
  writer (numbered and not) and a link swapped in at the sidecar on each move through `fsview_sidecar_seam`, a record
  whose `with=` names a file, a path with a line break, no replace with
  renameat2's flag and with the fallback forced through `fsview_rename_fallback_force`, another writer at the
  name between the fallback's check and its rename through `fsview_rename_seam`, a case-only rename, a rename and
  a trash stopped half way through `fsview_stop_at`, the busy check through real queued jobs, trash and restore of
  a file, a folder and a notebook in both forms, a name taken, refused restores, the copy request and job with the
  floor and a failed write through `copy_seams`, a source that changes, and leftovers swept). On the Mac only the
  fallback runs; CI's Linux job runs the same file with renameat2's flag, and docs/TESTING.md has the Scribe's
  check of the flag, of one rename into the trash and of inode numbers.

## Files: the place (2.2, issue #124)

`browser.rs` has a second mode beside the picker's. `PickSpec { kinds, title, start, mode }` says what the browser
was asked for: `PickSpec::import()` is New notebook's From a file... (pick mode, as above), `PickSpec::place()` is
Files (place mode), opened from the Library's Files card, that card's menu's Open, and the `files` action. It is
hosted the same way (`LibraryState.files`, `files_open_place`), and closes back to the Library.

- **The root** lists Import, Documents, Downloads, Templates, Photos, Fonts, Kindle fonts (the storage's `fonts/`),
  PDF copies, Trash and All storage: Import and All storage always, every other place when its folder is there.
  The free space line stays at the top. Place mode walks with the pick flag off: Grimoire's `PDFs` and `trash` are
  looked into there (read only), `notebooks` is refused as everywhere. Nothing under `PDFs` or `trash` is offered
  for import, by a card's rows (the zone a pick would refuse) as by the jobs (which refuse them anyway).
- **The Files card.** Hidden until settings.ini `files_card` is 1, which the root's last row, "Show Files in
  Library", sets (in pick mode as in place mode, while the card is hidden). Shown, it is the last card of the
  Library's top level, after every folder and notebook (`reload` appends it; it is in no folder), so no notebook
  moves for it; in a big Library that is the last screen of cards. Its `...` (or a hold) opens its menu: Open,
  Hide from Library, Cancel. Its second line is the free space when it fits the card, read when the Library
  reloads (one statvfs), not at each draw.
- **The path bar is Files' alone.** Inside a place, the band under the header is 120 px: the path's parts (Files,
  the place, each folder) each a target the bar's height that opens it, the folder shown opening the Go to sheet
  (the places that are there, then the storage's other top folders by name, but a name a row would not take, with a
  line break; rows that do not fit the screen are left out, All storage reaches them). The tap reads the storage
  root at once, at most 200 ms in all (`root_listing`: names and kinds, a stat only where the kind is not known); a
  root that takes longer gives the folders read by then. A path too long for its room keeps Files, one "..." (which
  opens the last part it stands for) and the last parts. The picker keeps its path line as text, naming a folder by
  the place that holds it however it was reached (as before Files; the path bar names the place the way in started
  at, as Back goes), and the Library's own folders are as they were (the owner's narrow reading: the Library's code
  paths are untouched but for the card, the hold and the hosting seams).
- **Sort and Show**, two chips on the bar (not in the Trash place, which keeps its own order and lists all it
  holds), kept in `files_sort` and `files_show`. Sort: by name (`name_cmp`), the newest first or the largest first,
  folders first each time (by name under Size), ties by name, a row with no stat last (`files_cmp`). Newest and Size
  need every row's stat: the rows are made from the listing (nothing is read again) into `next`, stat-ed in slices
  of at most 20 ms a tick, then sorted and shown at once; the rows on screen stay as they are meanwhile, a folder
  entered so shows no row before, and the Loading notice comes after a second. The listing's cap (5,000) holds.
  Show: the PDFs, pictures and fonts Grimoire can use (and folders), or every file: the others greyed, and the links
  by name ("link, not followed"), which fsview's listing keeps in `links` as it leaves them out (within the same
  5,000 rows, with "Showing the first 5000." when any is left out); a link is never entered, opened or stat-ed
  through. View, a third chip, is the list or Covers (`files_view`; the browser's own setting, `Browser::set_view`,
  not a field of `FilesPrefs`: a picker is always a list): "Files: previews and the Covers view", below.
- **Item cards.** A picture, a font and any other file have cards, as a PDF and a folder do: the details say what
  the file is, its size and its date, and what is known of it without reading it in the UI process (a font of
  `grimoire/fonts` whose check passed: its family, from the check's own verdict, `userfont_family`). No user's
  file is parsed for a card; pages and picture sizes wait for the worker (previews). A PDF offers Import as
  notebook or Open its notebook as the picker does; a PDF of the PDF copies opens the notebook it was written from
  (the one whose `export_mirror_path` it is). A picture offers Use as template and Use as photo (issue #146, below);
  a font Add to fonts (issue #161, below); other files offer nothing else, but Rename and Delete inside Grimoire's
  own folders, which a picture and a font have there too (below, issue #144). Every act checks the file or folder again first, by its path and its
  identity ("File changed. Try again.").
- **The Trash place** lists `grimoire/trash` through the storage writes' trash listing
  (`fsview_trash_entries`, read by name alone, no stat: the newest first by the time in each entry's name, a name of
  no known form last): a file or folder trashed from Grimoire's folders (`files-<stamp>-<4 hex>`) by the last part
  of where its record says it was (`FsStorage::trash_record`, read for the rows on screen only), a notebook
  (`<id>-<time>`, a folder) by the name its `notebook.ini` there holds (opened through the walk, as the listing is,
  and cut as the store cuts a name), a page (`<id>-p<page>-<time>`) by its notebook's name, each with its date; a
  `files-` entry whose record does not read, and a name of another form, as it is. Entries are not entered; a
  file's, folder's or notebook's has a card with Restore (issue #144), a page's none.
- **A Library card held** `HOLD_MS` opens its menu as its `...` does (a notebook's, a folder's, the Files card's);
  the lift after it does nothing.
- **Actions** `files` (108) and `home` (109) act in the Library, with no default key and no Buttons or Gestures
  row (they are bound by name, as the Library's New notebook and Share are), from a key or a gesture, over the
  Library and inside Files alike. `home` goes to the home folder ("Files: home", below).
- **Seams left for the later Files work**: `BrowseMode` and `FilesPrefs`, `PickSpec.start` (opening at a folder).

## From a file... and Use as template (2.2, issue #146)

A picture from anywhere on the Kindle becomes a template or a photo by a copy into `grimoire/templates` or
`grimoire/photos`, made by the copy job (`BgKind::CopyFile`, above). Two ways ask for it.

- **A picture's card in Files** offers Use as template and Use as photo, but never the copy into the folder the
  picture is already in, and neither out of a place a pick never takes from (Grimoire's PDF copies). The card's
  file is checked again first ("File changed. Try again."), then `copy_request` checks the walk, the file as
  listed, its size, its path and the floor; a refusal is said at once (What is said, below) and logged with its
  reason, no job runs and nothing is written. Files stays where it was.
- **The Templates and Photos sheets end with a From a file... tile** (`tplsheet.rs`): the last tile, after every
  picture, so that no picture's tile moves for it (with 24 templates upright it is page 2's only tile; in the empty
  sheet it sits under the text, in the grid's last row). It opens the picture pick, `PickSpec::picture(to)`: pick
  mode with `PickKind::Picture` alone (the names the template job takes: .png, .jpg, .jpeg, .pgm), the title "From
  a file...", a root of Documents, Downloads and All storage (no Import: that place is the imports', its rows their
  statuses and Look again), and a picture's card with that sheet's copy alone, first, then Cancel. The sheet stays
  open under the pick: Back at the pick's root comes back to it, and so does a copy asked
  (`BrowserResult::Copying`), after which the tile waits (an hourglass, not tappable) until the copy job is no
  longer queued or running (`bg_pending`, which counts a child until the app's tick reaps it). Then the folder is
  read again as the sheet opened on it (the same paper selected) and the new picture, the first file not listed
  before, is put in view; its tile waits for its preview and fills in when the previews job ends, as a picture
  copied over USB does. A copy that failed leaves the tiles as they were, and one refused when it was asked for
  leaves the pick up, for another picture. A sheet opened while a copy into its folder runs waits for it the same
  way. The copy's end waits for a pen or finger that is down on the sheet (`tplsheet_tick`): reading the folder
  makes the sheet anew, which would forget the press (its lift would close the sheet as a tap outside does) and
  move the tiles under it, so the lift comes first, on the sheet as drawn, and the folder is read at the tick after
  it.
- **Who hosts the pick.** Over New notebook the Library does, as it hosts New notebook's own From a file...
  (`files_open_picture`; More layouts... there has templates only). Photos..., and the editor's More layouts...,
  open from the editor, where the picker had no host: the editor hosts it itself (`EditorState.files`), as it hosts
  Copy to notebook's picker (`destination`): drawn over the whole screen by `compose`, its contacts, keys (Esc and
  Back up a level, the page keys its screens), ticks, `files.*` probes and taps routed to it while it is up, the
  panel and the clock corner taken with it (`sheet_open`, `corner_sheet_open`). The notebook stays open under it as
  it was: the page, its view, its undo history and the sheet's page of tiles; the page's idle save runs under it as
  under any sheet (`idle_save`), the rest of the page's tick waits until it closes. A turn and a wake keep it up;
  it closes with the sheets, the notebook or the screen (`files_drop`, which takes its "Loading..." notice down
  with it wherever it closes). The pick is handed one setting, whether the Files card is in the Library
  (`FilesPrefs.card`, for its root's "Show Files in Library" row): Sort and Show are the Files place's. The other
  way the plan named, a trip to the Library and back with the page kept, was not taken: it closes the notebook (its
  undo history and view go) and needs the sheet opened again on the way back, for no less code.
- **What is said.** A copy that is not made says why where a sentence the screens already had names the cause
  (`copy_refusal`, bgwork_copy.rs), both when it is refused at the request and when its job ends (the job's exit
  status, `CopyFail`): "Too big (over 16 MB)." for a picture over what the template job takes of a template or a
  photo, which is refused before a byte is copied and again in the job (so nothing is copied that could never be
  used, and nothing says it was); "Path too long." for a path that does not fit the job's, or a name too long in
  the folder; "File changed. Try again." for a file that is no longer the one listed (at the request the folder is
  read again too). Every other cause says "Couldn't copy file. Is the storage full?": the floor, a write that
  failed, and the rare ones with no sentence of their own (a link on the way, every name up to " 99" taken), which
  grimoire.log names. A job's end is said wherever the user is (app.rs, `copy_told`); a copy that went in says
  "Copied to Templates." (or Photos), unless the sheet of that folder is in front (`library_sheet_folder`,
  `editor_sheet_folder`), which shows the new picture itself.
- **Strings**: Use as template, Use as photo, Couldn't copy file. Is the storage full?, Copied to %s. ("From a
  file...", "Templates", "Photos", "File changed. Try again.", "Too big (over %d MB)." and "Path too long." were
  there.)
- **Tests**: `browser.rs`'s unit tests (the picture pick's root and rows; each card's copies), `test_tplsheet.rs`
  `from_file_tile` (the tile's place and pages, its tap, the wait, the folder read again with the new picture in
  view, a failed copy) and the empty state's paragraphs above the tile, and the scenarios `files_8_use_as` (Use as
  template and Use as photo from Files, " 2" for a name taken), `files_9_copy_room` (the floor, through
  `GRIMOIRE_COPY_FREE_BYTES`), `z_tpl_c_from_file_library` (the tile over New notebook), `z_tpl_d_from_file_full`
  (a copy whose writes fail, through `GRIMOIRE_COPY_FAIL_AFTER`) and `z_tpl_e_from_file_editor` (the tile over the
  page for templates and photos, with the page, a stroke and its undo kept, through a turn and a wake). For what is
  refused: `test_fsview_writes.rs` (the request and the job on a file one byte too big, a path of 590 bytes, a
  source changed or gone, a name too long once numbered, each with room and without where it matters, and the job's
  exit status read back), `bgwork_copy.rs`'s `what_a_refused_copy_says`, and `files_9_copy_refused` (Files' two
  rows and the tile's pick on a picture too big, and a path too long; `tests/files_copy_refused.py` plants them).
  `test_tplsheet.rs` `a_copy_ends_under_a_contact` and `z_tpl_f_from_file_press` hold the copy's end under a
  contact, and `z_tpl_g_from_file_keys` the pick's keys over the page.
- **Fonts** come in the same way, by the same job and the same kind of pick: "Add a font... and Add to fonts",
  below.

## Templates from a notebook (2.2, issue #195)

The Templates sheet has a From a notebook... tile beside From a file..., over the editor and over New notebook. It
opens a pick of a notebook and then one of its pages (`NotebookPicker::start_pages`, `notebookpicker.rs`). Over the
editor the page picked becomes the open page's template; over New notebook, the notebook it creates opens on it.
The page's key (`store_page_template_key`, from the notebook, the page and its file as it is now,
and this notebook's page size) is given an id in this notebook's `bg/index.ini` at once, and `BgKind::PageTemplate`
(`bgwork_template.rs`) draws that page, paper and ink, as the notebook's gray page-size picture. The page takes the
picture's paper at once, as a template's first use does, and draws white until the child has written it; the
staying notice says "Making template..." meanwhile, and the page is drawn again when the job ends (`app.rs`,
`editor_page_template_done`). A page whose own picture is missing is not made into a template (the log says so),
and neither is one whose id the index does not have. The Templates and Photos sheets now take the Paper row's
place and its rows exactly (`templates_sheet_rect`): over the editor, the Paper sheet's place and tiles; over New
notebook, its card and paper grid (`new_notebook_paper_place`), the Templates sheet at the same y as New
notebook's papers. Either way six columns, three rows, the same tiles, a page of eighteen upright and sideways.

## Add a font... and Add to fonts (2.2, issue #161)

A font file from anywhere on the Kindle, its own fonts folder too, is copied into `grimoire/fonts` by the copy job
(`BgKind::CopyFile`, `CopyTo::Fonts`, above). There it is a file of that folder as one copied over USB is, and
"Your own fonts" (above) holds for it: the UI process never parses it before the check has passed its bytes.

- **The Font sheet's Add a font...** is the last item of Your fonts, after every font, so that no font's row
  moves for it: under the folder's text while the folder is empty, on the page of the last font, alone on the
  next page when that page is full (`library.font.page` counts it). It opens the font pick, `PickSpec::font()`:
  pick mode with `PickKind::Font` alone, the title "Add a font...", opening at its root, which has the Kindle's own
  fonts folder first (Kindle fonts, the storage's `fonts/`, when it is a folder: no row when it is missing or a
  link), then Documents, Downloads and All storage, and no Import. A folder lists its folders and its `.ttf` and
  `.otf` files, by name; a font's card is its size and date, Add to fonts first, and Cancel. The sheet stays open
  under the pick, as the Templates sheet does under the picture pick: Back at the pick's root comes back to it,
  and so does a copy asked (`BrowserResult::Copying(CopyTo::Fonts)`), after which the row waits (an hourglass,
  greyed, no tap: `font_copying`) until the copy job is no longer queued or running. Then the folder is read again
  as the sheet opened on it and the page of the new file, the first not listed before, is shown. Its row says
  "Checking..." under the notice "Checking 1 font..." and takes no tap; when its check has passed it shows its
  name drawn in itself (the check's preview) and can be tapped. The added font is listed, not applied: a tap applies it as any row's does (#115). A
  copy that failed says why and leaves the rows as they were; one refused when it was asked for leaves the pick
  up. A sheet opened while a copy into `grimoire/fonts` runs waits for it the same way, and the copy's end waits for
  a pen or finger that is down on the sheet (reading the folder numbers the rows anew). Over a notebook's page
  (Settings opened from the editor) the sheet has no such row (`font_add_offered`): the Library's picker is drawn
  on the Library's screen only.
- **A font's card in Files** offers Add to fonts for a `.ttf` or `.otf` that is not one of `grimoire/fonts`
  already (in that folder or a folder of it one level down, which is what the Font sheet lists: one deeper is
  offered), never out of a place a pick never takes from (Grimoire's PDF copies, the trash, whose entries have
  Restore alone). The card's file is checked again first ("File changed. Try again."). A copy that went in says
  "Copied to Fonts." unless the Font sheet is in front, in the Library or over a notebook's page
  (`library_sheet_folder`), which shows it.
- **The Kindle's fonts folder is read only**, as every folder outside Grimoire's own and the Kindle's documents is
  (`fsview`'s zones; documents since 2.4, issue #484, what is inside it only): a
  font's card there is Add to fonts and Cancel, with no Rename and no Delete, and the storage layer refuses a
  rename, a delete or any write there whatever a card would offer. Grimoire writes nothing into it, not even a
  mark or a cache: what the check keeps is kept for `grimoire/fonts`.
- **The copy gives a font nothing.** The job reads the source as bytes and writes them under the copy job's rules:
  the walk (no link, one device), the file the user saw (its `FsStat` identity, at the request and in the job,
  and again at the end of the read), a name the rules allow and no longer than the fonts folder's scan takes of a
  font's path there (`USERFONT_REL_MAX`, 200 bytes, " 2" included: a longer one would be copied and never listed,
  so it is refused as "Path too long."), no more than the font check's own limit (refused
  before a byte is copied: "Too big (over 24 MB)."), the floor, and a rename that never replaces a file (" 2"
  for a name taken). While it is written the copy is `.grimoire-copy-<pid>.part`, a dot-name, which no listing
  shows and which the fonts folder's scan takes for no font (`name_kind`), so a copy cut short is never taken for
  a font: a failed write removes it, and one a power cut left is removed by a later copy into that folder (the
  copy job's sweep, above). The copy is synced before its rename. Once it is in, the app asks for the folder to be looked at
  (`userfonts_added`, from `copy_told`) once the file is as old as the check asks of any file before it reads it
  (`STABLE_AGE_S` and half a second), so that one check passes it; no look is queued before that, as it would only
  find the file too young. Nothing in the writer or the UI parses, applies, measures or loads the file before its
  check has passed it: until a verdict for those bytes is where verdicts are kept, the Font sheet lists it by name
  with no tap, and a load of it is refused. A preview of it in Files' Covers view is made by the sandboxed worker,
  as for any font in Files (issue #145): a sample, which is no check and gives the file nothing. In the pick, on a
  card and in the sheet nothing opens a font file: rows are names, sizes and dates; a card names a family only from
  a passing verdict (`grimoire/fonts` alone); a file of the Kindle's folder is listed by name and size.
- **Kinds.** The pick and Files' cards offer `.ttf` and `.otf`, the names Files' rows have taken as fonts since
  issue #124 and the ones the sheet's own text asks for ("Copy .ttf or .otf files into grimoire/fonts over USB.").
  The Kindle's folder may also hold collections (`.ttc`, `.otc`: the check takes the first face of one copied
  over USB), web fonts (`.woff`, `.woff2`, which the check refuses), and other files: none of these is offered.
- **Strings**: Add a font..., Add to fonts. ("Kindle fonts", "Fonts", "Copied to %s." and the copy's refusals
  were there.)
- **Tests**: `browser.rs`'s unit tests (the font pick's root with and without the Kindle's folder, a link in its
  place, its rows and its card inside and outside `grimoire/fonts`; a font's card in Files, the Kindle's folder
  read only, a collection and a web font as other files), `library.rs`'s `the_font_sheets_add_a_font_row` (the
  row's place and pages, its tap, the wait and its end, held under a contact, no row over a notebook's page),
  `rust/tests/test_addfont.rs` (the pick and the real copy job and font check with real workers: no font before its
  check passes, and only those bytes; a Covers preview, the worker's, which gives a copied font nothing; a font that
  fails its check; a copy cut short and what a dead copy left; a
  link, a linked folder and a file swapped between the listing and the tap; too big and the floor; a name taken and
  names the rules refuse; the Kindle's folder unchanged; the look held until the copy is old enough),
  `test_fsview_writes.rs` (the name rules at the request and in the job, for every folder), the scenarios
  `files_19_add_to_fonts` (Files' card, " 2", a file its check refuses, the trash), `files_20_add_font` (the sheet's
  row, the pick from the Kindle's folder and from Documents, the wait, the check, a name taken, a refused file, no
  row over a notebook's page), `files_21_add_font_full` (a copy whose writes fail),
  `files_22_add_font_over_a_notebook` (the sheet over a notebook's page while a copy runs: it waits, lists the
  font, no toast), `files_23_add_font_sheet_waits` (the sheet opened in the Library while Files' copy runs: it waits,
  then lists the font), `files_24_add_font_while_checking` (the pick opened while a font's check runs: the sheet's
  notice is not over it) and `files_5_cards`, and
  `make l10n-check`'s `fonts-add` runs (the sheet, the pick and both cards in every language, in Classic) and
  `fonts-card` runs (Files' card in Gothic).

## Files: rename, delete and restore (2.2, issue #144)

The screens on the storage writes above: Files' cards (`browser.rs`) rename a file or folder and move it to the
trash, and the Trash place puts an entry back. Pick mode (New notebook's From a file..., and the picture pick of the
Templates and Photos sheets) offers none of it.

- **Where.** A card offers Rename and Delete only on a file or folder inside Grimoire's folders for the user's files
  or inside the Kindle's documents folder: what `FsStorage::can_write` allows (the allow-list, `write_zone`: what is
  inside `import`, `templates`, `photos`, `fonts`, `stickers` and `notes`, at any depth, never the folder itself nor
  `import/done` itself; since 2.4, issue #484, what is inside `documents`, never `documents` itself nor its
  `dictionaries` and `Downloads`). Every other place stays read only, and so do PDF copies and the trash itself. A
  text file in documents opens as a text note read only (`editable`). The two rows follow the rows a card has for its kind (a
  folder's Open and its import, a PDF's import, a picture's Use as template and Use as photo, issue #146) and stand
  above Cancel: a template's card is Use as photo, Rename, Delete, Cancel.
- **Why not** (issue #476: the rows were left out with nothing said, and a folder's card seemed to offer Delete at
  random). Where a Files card has no Rename and Delete, one line above its Cancel says why (`card_why`, the runner's
  `files.card.why`): "Files does not delete a folder the Kindle uses." on `documents` and its `dictionaries` and
  `Downloads` (2.4, issue #484; `fsview_kindle_folder`), "Files does not delete a folder Grimoire uses." on a
  folder Grimoire uses (its own folder, a folder of it such as `import`, `templates`, `PDFs` or `trash`, and
  `import/done`), else "Files deletes only in Documents and in Grimoire's folders for your files." (the storage's
  Downloads, the Kindle's fonts, any other folder of the storage, a file in Grimoire's own folder, what is inside
  PDF copies). A pick says nothing of it (it never offers them), nor
  does a trash entry's card (Restore) or a link (no card). A held item (an import's, a font in use) keeps its rows,
  and their toast says why when tapped ("Importing now.", "Font in use."): whether an import holds it can change
  while the card is open. The card's height takes the line in (two lines at most, 100 px), and the tallest folder
  cards fit the screen upright and sideways (`a_folder_card_and_its_why_fit_the_screen`). Scenarios:
  files_55_why_no_delete, files_56_why_es_fit (each on `tests/files_documents_tree.py`).
- **Check first.** Every act checks the card's item again before it does anything (`unchanged`): by its path and its
  identity. A file must have the device, inode, size and time it had when its card opened; a folder the same device
  and inode (not its size and time, which change with what is put in it), so another folder renamed to its name is
  refused. A card whose stat is not known acts on nothing. Refused: "File changed. Try again." and the folder is read
  again, in the listing's slices. fsview's writes check again themselves at the moment they act, by the same rule
  (`FsStat::same_item`, which the card's check calls too: a file by `FsStat::same`, a folder by its device and inode).
  Until issue #476 they compared a folder's size and time as well, so a folder that anything was put in or taken out
  of after it was listed (a writer over USB, an import writing its mark into its folder) was refused at its Delete
  and its Rename with "File changed. Try again." (files_54_delete_changed_folder).
- **Held by an import.** Rename (before the keyboard opens) and Delete ask `FsStorage::busy` (through the writes):
  what a queued or running import works on, what is inside it, the folder a held PDF is in, and while a previous run's
  import holds the lock everything in `import/`; and a template or photo picked for a page, until the job that copies
  its picture into the notebook has ended (`bg_job_pictures`: renamed or deleted before, the page would draw white).
  Held: "Importing now." and nothing is done. (The previous run's hold is never left behind by a run that ended:
  `import/.lock` is a flock, which ends with the last process holding it, and only an import's children keep it;
  the tick tries it every 10 s while another process holds it, `detached_poll`, issue #476's check.) A picture whose
  copy into templates or photos waits (Use as template, Use as photo) is not held: renamed or deleted before the copy
  job has opened it, it is not copied, and the copy's end says "File changed. Try again.".
- **Rename** opens the keyboard (the Library's, hosted by the browser: `Browser.kb`, drawn over Files, its keys
  refreshed alone; a hardware keyboard's keys reach it through `library_keyboard_area`, and Esc or Back is its Cancel)
  with the name, titled Name (or Folder for a folder), the caret before a file's extension, so typing edits the stem
  and the extension stays in sight. A name the keyboard cannot show exactly as it is is not offered to it, and the
  toast says why: "Name too long." (96 bytes and more: its end would be cut away) or "Name can't contain %s" with
  `U+XXXX` (a control character, which the keyboard leaves out of its text), so Done can never rename a file to a name
  nobody typed. Done with the name as it was renames nothing and checks nothing, and neither does an empty name, as
  the Library's keyboards do. Else Done checks `fsview_name_check` first and says the rule broken, keeping the
  keyboard up with the name to put right: "Name can't contain %s" (the character; a control character as `U+XXXX`),
  "Name can't start or end with a space.", "Name can't start or end with a dot." (a leading dot would hide it), "Keep
  the extension %s." (the old one, with its dot), "Name too long." (over 255 bytes). Then the allow-list for the new
  name, with the keyboard kept up too: "Name can't contain .sdr" (an ending the Kindle's reader keeps for a book's own
  folder, which no listing shows) and "That name is taken." (a name Grimoire keeps for itself there: `done` in
  `import`). Then `FsStorage::rename`, which never replaces: a name taken says "That name is taken." and keeps the
  keyboard up (no " 2" is offered), and a path of 600 bytes "Path too long.". Renamed: its row has the new name, where
  that name belongs in the rows' order.
- **Delete** asks first, as the Library asks before a notebook goes: the card's Delete (after the check, and not for a
  held item) turns the card into the Library's question, drawn as its sheet (`sheet_rect`, `ui_sheet`): `Delete "name"?`
  (a long name cut with "..." so the question mark stays), "Delete (moves it to grimoire/trash)" and "Keep it". Keep it,
  a tap outside the sheet, Esc and Back move nothing. Only its Delete moves the item: the check again,
  `FsStorage::trash`, then "Moved to grimoire/trash" and its row gone. Restore undoes it, until the Trash place's Empty
  trash deletes it for good ("Files: Empty trash", below). A `trash` folder removed whole over USB is made again as
  Files opens (as every start makes it; a link at its name is left alone and refused), so Delete does not fail until the
  next start.
- **The question is seen before it is answered.** The tap that opens it changes at once what the next tap lands on, and
  the panel shows the question later (a frame takes about 270 ms to show, docs/INK-PERFORMANCE.md), so the second of two
  taps at one place on the card's Delete would answer a question nobody saw. Two things keep it from that, wherever the
  card and the question are drawn. The time: the screen says it drew a question (`app_ask`, as it draws one for the
  first time or at a new place), `app_flush` notes when the frame that carries it goes to the panel (`App.asked`), and a
  contact answers only if it came down `PEN_REOPEN_MS` or more after that (450 ms, the time the Graph waits before a
  pen's second tap on a node counts), by the kernel's time of the contact's frame where the kernel says, else by when it
  was read (`app_asked_seen`). A contact that came down sooner is let go, down to its lift, wherever it landed: it is
  not Delete, not Keep it, and outside the sheet it does not close the question. Esc and Back are no contacts, and close
  it at once. The place: the sheet is in the Library's place for it, but moved down or up by the least that keeps its
  Delete a tap's slop (`ui_px(30)`) clear of the card row that opened it (`question_dy`: the card's Delete, where the
  finger is), so a tap where the first one was lands on no Delete even once the question has been shown. The Library's own
  question for a notebook has the same guard on its Delete row (`library_event_in`); its Keep it answers at once, and
  moves nothing.
- **The font in use.** Settings names Classic's own font, and its Bold file, by their paths under `grimoire/fonts`
  (`font=file:<path>`, `font_bold=file:<path>`), so a file gone from that path would leave the next start in
  Terminess. The browser is told both names before a card acts (`fonts_named`) and knows the item by identity
  (`font_part`: device and inode of the file the setting names, or of the folder it is in). Delete of such a file, or
  of the folder that holds one, says "Font in use." before its question and again at the question's Delete, and moves
  nothing. Rename takes the setting along in the same step: the names as they will be are worked out first (a path
  Settings cannot keep, over 200 bytes, is refused with "Name too long." before anything is renamed), then
  `settings.ini` is saved with them and the font applied from its new path, still drawing (`font_follows`). What the
  font check found goes with every font file renamed in Files, in use or not, and with the files of a renamed folder
  (`userfonts_renamed`): the verdict and its companions are renamed from the old path's key to the new one's (a key is
  path, size and time; the rename changes the path alone), so the file is not checked again. The SHA-256 in the
  verdict still ties it to the bytes, compared at every load.
- **After a write the folder shown is not read again.** A rename, a delete and a restore tell the listing Files holds
  what changed (`entry_changed`: the entry's new name, or the entry gone) and make the rows again from it, as Sort and
  Show do: the folder shown is not listed and none of its rows stat-ed anew, which for a folder of thousands sorted by
  newest or size would hold the UI for all of it at one go. The other rows keep what they had read (sizes, names,
  counts), and the screen of rows stays where it was. Only an act that found the item changed reads the folder again
  (`reread`), a slice a tick with the Loading notice, as any folder is read. A file put there over USB meanwhile shows
  the next time the folder is opened. Three writes read something else, each at one go on the UI thread: a font file
  renamed is stat-ed once, and a folder of fonts renamed is listed and its entries stat-ed, for the keys the check's
  results go to (`userfonts_renamed`); the font in use, renamed, is read and hashed again as it is applied from its new
  path (`userfonts_apply`; where Settings names no Bold file and the font has no bold weight of its own, `fonts/` and
  its folders are listed for one); and a notebook restored has the store read the Library's notebooks once
  (`store_restored`) and the Library under Files once more (`reload`).
- **The Trash place** lists the trash as before (fsview's trash listing, newest first by the time in each name), each
  row with its size and date; the root's Trash row has the trash's size beside its path (an empty trash its path
  alone, and an entry of no bytes no size: a size label rounds up to "1 KB"). Past 5,000 entries (every deleted page
  is one, and the trash only grows) its listing, `FsListing::start_trash`, reads on to the folder's end in its slices
  and keeps the newest 5,000 by the time in each name, where any other folder's stops at the first 5,000 the storage
  gives: what was deleted last is always listed and can be restored ("Showing the first 5000." is said). The sizes
  come from `FsStorage::trash_sizes` (`TrashSizes`), a walk of the trash in slices of at most 20 ms a tick, begun when
  the root or the Trash place first shows in a session and again after each write: regular files at any depth by their
  size (a `files-...` entry counts its item, not its record), no link followed or counted, nothing on another device
  or deeper than 16 folders entered; an entry's size shows once it is read to its end, the total once the walk is
  through. A file's, folder's or notebook's entry has a card: its name, size and date, and Restore alone (no delete of
  one entry: the place's Empty trash deletes them all, "Files: Empty trash", below). A page's entry has none (its place
  in its notebook was never kept).
- **Restore** (`FsStorage::restore`, after the check): a file or folder goes back where its record says, " 2" when its
  name is taken there: "Restored to %s." with its folder (a book with its sidecar, "Files' storage writes" above; one
  whose sidecar's name is taken there goes back with it at the first name free for both; one whose sidecar another
  writer took the name of meanwhile says the same, and the folder is read again, so the entry left is listed by the
  sidecar's name). A notebook (the name `store_delete` gives it, so the
  Library's deletes come back too, or the record form) goes back to `notebooks/<id>`; then `store_restored` gives it "
  2", " 3"... when another notebook of its Library folder has its name (in any ASCII case: their PDF copies would be
  one file), keeping its modified time (it goes back to its place in the Library's order), and has the Graph's index
  look again; "Restored to %s." with its Library folder (Notebooks at the top). The store reads the Library once for
  the names taken and hands that list to the browser. One whose " 2" could not be written is back under its own name,
  and the toast names its own folder; one whose `notebook.ini` does not read is back in `notebooks/` unlisted, and no
  toast names a folder for it (the log has each). The browser answers `BrowserResult::NotebookBack` and the Library
  reads its notebooks again at once (`reload`), under Files. An entry that held nothing (a trash cut off) is removed
  and says nothing. Refusals: "Couldn't restore. Name taken." (every name to " 99", or the notebook's id), "Couldn't
  restore. Folder gone.", "Importing now.", else "Couldn't restore." (a record that does not read, a place Grimoire
  does not write in). A notebook's mirror PDF is made again at its next change.
- **Words** (Spanish beside each; Japanese is nebuff's): Restore, Importing now., Name can't contain %s, Name can't
  start or end with a space., Name can't start or end with a dot., Keep the extension %s., Name too long., That name
  is taken., Couldn't rename., Couldn't move to trash., Couldn't restore., Couldn't restore. Name taken., Couldn't
  restore. Folder gone., Restored to %s., Font in use. Reused: Rename, Delete, Delete "%s"?, Delete (moves it to %s),
  Keep it, Moved to %s, File changed. Try again., Path too long., the keyboard's Name and Folder, Notebooks.
- **Logs** (no names): the storage writes' own lines, and `files: the trash holds N entries, N files, N KB (read in T
  ms)` once a walk of the trash is through, and `fonts: a rename in Files: what the check found of N font file(s) went
  with them` (docs/KINDLE.md).
- **Tests**: `browser.rs`'s unit tests (a folder card's check by identity, each refusal's words, Rename's rules and
  places, a name nobody typed never given, the allow-list's words, Delete's question, the question answered only once it
  has been shown and its Delete never under the row that opened it, Delete then Restore, a notebook the Library deleted
  coming back as " 2", a trash past the cap keeping its newest, a write changing its row with no folder read again, the
  font in use, a restore the store could not finish, a trash removed over USB), `test_fsview_writes.rs`'s trash sizes
  (slices, depth, links, the record left out), its listing past the cap and a picture a page still waits for, and the
  scenarios `files_8_rename` (every rule, a name taken, a good name, an empty one, Cancel), `files_9_trash` (Delete's
  question, Keep it, a tap outside it, its Delete, the sizes, Restore, a page with no card), `files_10_restore_notebook`
  (the Library's Delete, Restore, " 2"), `files_11_busy` (an importing PDF), `files_12_swap` (a folder swapped under its
  card, through the runner's `storage move`), `files_13_es_fit`, `files_14_es_fit_classic` (Spanish, each text checked
  for fit, upright and sideways, a picture's four rows with each of its copies' names among them),
  `files_15_font_in_use` (the font in use and its Bold file: Delete refused, Rename with
  the setting following and the font still drawing), `files_16_font_kept` (the next start), `files_17_es_font_in_use`
  and `files_18_delete_twice` (two taps at one place on the card's Delete, on a folder's card and a file's on a first
  row, upright and sideways: the question up and the item where it was; its Delete once it has been shown), and
  (2.4, issue #484) `files_64_documents_pair` (a book in documents deleted with its sidecar and restored, a restore
  whose sidecar's name is taken, the pair back numbered, Rename with the sidecar, a shared sidecar).
  `test_sec_font_verdict.rs` has the renamed font's verdict: no new check, in Grimoire's own folder and in the cache,
  and at the app's next start.

## Files: Empty trash (2.3, issue #330)

The trash's life: an entry comes in by one rename (the Library's Delete of a notebook, `<id>-<time>`; the Pages view's
Delete of a page, `<id>-p<page>-<time>`; Files' Delete of a file or folder of Grimoire's own folders, its
`files-...` folder with the record), the Trash place lists it with its size and date (the newest 5,000), Restore puts
a notebook, file or folder back, and Empty trash deletes every entry the place lists, for good. Nothing else of
Grimoire's removes anything there (docs/FORMAT.md, The trash). Before 2.3 the owner emptied it over USB.

- **Where it is.** The Trash place's path bar has no Sort, Show or View chip (it keeps its own order and lists all it
  holds), so its one chip, at the bar's right as the other places' chips are, is Empty trash (`B_EMPTY`), drawn in the
  same chip (`draw_path_bar`). It shows only while the place lists an entry, once the trash's size walk is through (the
  question says it), and while no Empty trash is queued or running (`Browser::empty_offered`): an empty trash has none.
  The chip comes with no new draw of the rows: the tick draws the path bar again when it comes or goes (`empty_tick`).
- **It asks first**, in the question's sheet the Delete question uses (`sheet_rect`, `ui_sheet`, the same wait before it
  takes an answer, `app_ask`): "Empty the trash?", under it "12 entries (3.4 MB) will be deleted for good." (the rows it
  lists and their bytes from the walk, `TrashSizes::sum_of`, as the question opened; each row's size is rounded up to a
  whole KB on its own and the total once, as the root's Trash row is, so the rows can add up to more than the question
  says), then Empty trash (the act, framed as the Delete question's Delete) and Cancel. Cancel, a tap outside the sheet,
  Esc and Back ask nothing.
- **The job**, `BgKind::EmptyTrash = 13` (`bgwork_empty.rs`, `FsStorage::empty_trash`). The question's Empty trash keeps
  the names of the entries the place lists (`empty_request`) and queues the job as one the user waits on; the child is a
  fork, so it has the names. It opens the trash by the walk and checks its identity (a trash that is a link, or not the
  folder `FsStorage::open` noted, is not emptied), and acts only on the names it was given, each one name, no dot-name:
  never the trash itself, never an entry that came in since (it is not named), never anything outside. An entry the
  place does not list (a link or anything else not a folder or a file at the trash's top, a name that is not UTF-8, a
  dot-name) is never named, so it stays after Empty trash. A page's file, or an entry that is a link, is one `unlinkat`
  of the name (a link goes as a link). A folder entry is opened (`O_DIRECTORY|O_NOFOLLOW`, on the storage's device), its
  lock taken (below), moved in one rename into `trash/.grimoire-emptying/` under a number, checked to be the folder
  opened (anything swapped in meanwhile goes back and is left), and only there emptied through its descriptor
  (`clear_dir`: each name looked at with no link followed, a folder entered `O_DIRECTORY|O_NOFOLLOW` on the same device
  and at most `EMPTY_DEPTH`, 64, down, anything else unlinked as itself) and removed. At the end the staging folder
  goes, and the trash folder is synced.
- **Busy entries are left.** A restore, a delete writing its `files-...` folder, and the job each hold the entry's
  folder's advisory lock (`flock`, `EntryLock`) while they work on it, and each leaves an entry whose lock another
  holds: the job counts it as left and goes on, a restore says "Couldn't restore.". This holds across processes too (the
  detached child Grimoire leaves at exit, a run started after it). On a storage that has no advisory locks nothing is
  held; there, as everywhere, the Trash place offers no card (no Restore) and no Empty trash while a job of its run is
  queued or running, and the staying notice "Emptying the trash..." says it works. One job at a time holds the staging
  folder's own lock; another finds it held and does nothing.
- **Slices.** It holds the only background child while it runs, so a run takes at most `EMPTY_SLICE_MS` (2 s by the
  machine's clock), then ends `CODE_MORE` (3) and is queued again behind whatever ranks higher (an export, the mirror;
  its next runs rank with the imports' slices), as a PDF import's slice is. Each run removes something (the time is
  looked at after each name), and goes on from the first name the run before did not look at (`next` in its count), so
  each name is looked at once. Measured on the development Mac, a busy one (`rust/tests/test_empty_trash.rs`, printed;
  four entries in five a page's file, one in seven a notebook's folder of six files, the rest a file's with its record):
  10 entries in under 1 ms, 1,000 in 170 to 200 ms, 5,000 in 0.85 to 1.1 s, each in one run. The Kindle runs such work
  several times slower (docs/beta2/PIXEL-LASSO.md, 5 to 8 times; docs/beta2/GRAPH-ALL.md, 20 to 30 times as the safer
  figure, storage costs not measured there), so 5,000 entries take some 5 to 30 s on it: up to fifteen slices, with
  whatever else was queued run between them. An export or the mirror asked for meanwhile waits at most one slice; Files'
  previews (a Covers screen's tiles), the packages' pictures and the Pages view's previews rank after the slices, so
  they wait for the whole job (some 5 to 30 s for 5,000 entries on the Kindle), while the staying notice says it works.
  A confirmed Empty trash still running or queued when Grimoire ends goes on in the detached child, its slices back to
  back.
- **Cut short** (the power, a killed child): what is left is a trash with fewer entries, every one listed whole and
  restorable, since a folder entry leaves the listing in one rename before anything in it is removed. At most the entry
  being removed is half gone, in the staging folder, which no listing shows (a dot-name) and nothing restores from, so
  no half notebook can be restored into the Library; the next Empty trash removes what that folder holds first. Its
  bytes count in the root's Trash size meanwhile.
- **Its end.** Each run adds what it did to `root/.cache/trash-emptied` (entries, bytes of their files, names left, the
  next name; a `files-...` entry's record is not counted, as the size walk leaves it out, so the toast frees what the
  question said; a file that has another link outside the trash, on a storage with links, is counted by its size as the
  walk counts it, though its data stays) under its request's tag (`job=`: the process, the time and the requests made
  before, given by `empty_request`); a run reads only a count under its own tag, so a count another request's runs wrote
  (the detached child of a session before, still at work) never moves this request's next name or its toast's figures.
  At the last run's end (done or failed) `poll_jobs` reads it (`empty_finished`, which removes its own), and the toast
  says what went and what was freed ("Deleted 12 entries, freed 3.4 MB.", 0 KB for nothing), wherever the user is; when
  that last run failed (its exit status, `bg_last_exit`, not 0: the trash could not be opened or written, or another
  Empty trash held its staging folder) and no run deleted anything, it says "Couldn't empty the trash." instead. Files,
  when it is up, reads the trash again in its slices (`trash_emptied`: the rows, the size walk, the free space), and the
  Trash place says "The trash is empty." when nothing is left (`none_text`). The Files card's free space is read again,
  and Settings > System > About reads the storage's figures as it is drawn.
- **Words** (English in Spanish, Japanese and Polish until they are translated): Empty trash, Empty the trash?, %d
  entry (%s) will be deleted for good., Emptying the trash..., Deleted %d entry, freed %s., Couldn't empty the trash.,
  The trash is empty. Reused: Cancel, %d KB.
- **Logs** (no names): `bg: the trash's emptying: N entries, N KB, N left, in T ms`, each run, and `files: the trash's
  emptying ended: ...` at the end.
- **Tests**: `rust/tests/test_empty_trash.rs` (exactly the named entries go and nothing outside; links in the trash,
  to a file and to a folder outside, go as links and their targets stay; an entry a restore holds stays, and a restore
  leaves one the job holds; an entry that comes in during the job stays; a run cut short inside an entry leaves it out
  of the listing and the next run removes it first; names not the trash's own, and a trash that is a link, are
  refused; a job that finds the staging folder held by another, run as the app runs it, deletes nothing and says so;
  the times), `browser.rs`'s unit tests (an empty trash offers no Empty trash; the question counts the rows,
  Cancel asks nothing, its Empty trash asks the job for the rows, and no card or chip while it is queued),
  `bgwork_empty.rs`'s (the toast), and the scenarios `files_44_empty_trash` (a notebook, a page and a file deleted, then
  emptied: the toast, the place empty, the Library as it was), `files_45_empty_trash_cancel` (Cancel and a tap outside,
  in Classic), `files_46_empty_trash_es_fit`, `files_47_empty_trash_ja_fit` and `files_48_empty_trash_pl_fit` (each
  text checked for fit), `files_49_empty_trash_failed` (the staging folder held: "Couldn't empty the trash.", both
  entries still listed and restorable), `files_50` to `files_52` (that toast's fit in es, ja and pl) and
  `files_53_empty_trash_size` (a photo of 3 KB: its row, the question and the toast each say 3 KB).

## Files: select several (2.4, issue #481)

Files acts on several files and folders at once: Delete moves them all to the trash, and in the Trash place Restore
puts entries back and Delete for good deletes them (`browser.rs`, "selection"). Each item goes through the one-item
path its card uses, one after another, so every check a card's act makes is made for each.

- **What can be selected** (`Browser::selectable`). In Files only, a file or folder whose card offers Rename and Delete
  (`writable`: inside Grimoire's folders for the user's files or, since 2.4, inside documents but for the Kindle's
  `dictionaries` and `Downloads`, "Files: rename, delete and restore", above), and in the
  Trash place any entry it lists (what Empty trash deletes), while no Empty trash is queued or running. A pick never
  selects. A tap on a row that cannot be selected selects nothing and its toast says why, the words its card would
  have (`card_why`, issue #476), or "Files does not delete a link." for a link (no card).
- **The way in.** The header's Select (the check mark, `B_SELECT`, before New text note; drawn only where a row on the
  folder can be selected) begins with nothing selected; a card's Select (`B_CARD_SELECT`, above Cancel, on a row that
  can be selected) begins with its row. Hold still opens a row's card; while selecting a hold is a tap.
- **Selecting.** The path bar's band holds the selection bar (`draw_select_bar`, its chips `sel_chips`): "N selected"
  at the left, then the chips Select all (Select none once every row that can be is selected), Delete (in the Trash
  place: Restore and Delete for good) and Done. A chip that does not apply (nothing selected; Restore with a page
  entry selected, which no card restores; Delete for good before the trash's size is known; Delete and Restore while
  Select all's stats are still being read; every chip but Stop while a batch is at work) is drawn gray and takes no
  tap. The chips are narrowed together to fit the band upright and sideways, a word too wide for its chip then taking
  two lines (in Spanish, upright, the Trash place's Borrar para siempre); the count takes at most a quarter of the
  band. A tap on a row selects it or lets it go: its check box (in the "..." place; a round mark at a tile's corner in
  Covers) is filled and the row framed, and only the rect around the row and the bar is refreshed (one Ui: the App
  keeps one dirty rect a flush, and GL16 leaves the unchanged pixels between them alone, so one refresh costs one
  waveform where two would cost two). The header has Back (even at home) and no Select, New text note or "..."; Back,
  Done and Esc end the selection, and so does another folder (`show_root`, `enter`). Swipes and the page keys turn the
  screens as before, and the selection is kept across them: it is held by path, with each item's stat as it was when
  it was selected (a tap reads it then), and a relist keeps only the items still listed (`sel_prune`). Select all
  takes every row of the folder that can be selected, on every screen, and reads the stat of each that the listing has
  not read yet (rows on screens never shown: `sel_scan`, for 30 ms at once, then on in the ticks, 5,000 rows at most),
  so a batch never takes a file put in an item's place for the item. While selecting, the tick draws the bar again
  only when what it would show is not what it shows (`sel_tick`: the stats all read, the trash's size known, Empty
  trash at work or done), and Empty trash's own path-bar tick stays out (`empty_tick`): an idle selection refreshes
  nothing (each Ui counts toward the cleaning Full).
- **Delete** asks one question first, the Delete question's sheet: "Delete 3 items?", "Delete (moves them to
  grimoire/trash)", "Keep them". With one item selected it is that item's own question (`Delete "name"?`), after the
  card's own checks (held by an import, changed since it was selected, a font in use: said instead, as the card says
  it). Nothing moves before the question's Delete.
- **Restore** (the Trash place) asks nothing, as a card's Restore does not. **Delete for good** asks first, as Empty
  trash does: "Delete for good?" with how many entries and their size ("2 entries (3 KB) will be deleted for good.",
  Empty trash's words), "Delete for good", Cancel. Its Delete for good asks Empty trash's job for those entries by
  name (`bgwork_empty::empty_request`, which deletes the entries named and nothing else) and the selection ends; the
  job's end says what went, as Empty trash's does ("Deleted %d entries, freed %s.", or "Couldn't empty the trash.").
- **The batch** (`Batch`, `batch_step`). Delete and Restore go through the items in the rows' order, as many as fit in a
  slice of 60 ms (at least one) at each tick of the main loop (30 ms), so the screen never freezes for the whole batch:
  a trash is about 100 ms an item on the Kindle (its writes are synced). The first slice runs at once, so a few items
  end in it. While a batch runs, taps, swipes and the page keys do nothing but a tap on the bar's Stop (in Done's place
  then, `B_SEL_STOP`: Live view's word reused, no new text), and the Library takes no key at all in Files but the
  light's steps (home, new-note, files and Back among them: `library_shortcut`); Stop ends the batch at once
  (`batch_hurry(0)`, then its end as any batch's), so a long one never holds Files for minutes; after a second the
  staying notice says how far it is ("Moving to the trash: 3 of 40...", "Restoring: 3 of 40...", `NoticeKey::Batch`),
  asked again at most as often as the panel redraws it. Each Delete item: its stat as selected, of a file or folder as
  listed (one never read, or of a link or another kind, counts as changed), not held by an import (`FsStorage::busy`),
  not a font Settings names, then `FsStorage::trash`, which checks the item and the imports again (a link put in an
  item's place is another inode: changed). Each Restore item: the entry checked against its stat as selected (as a
  card's `unchanged`), then `FsStorage::restore`; an entry whose folder is gone is tried once more after the rest, so a
  folder selected with it, put back meanwhile, takes it whatever their order; a notebook is told to the store, which
  reads the Library once a batch for the names taken and keeps the list up to date since (`store_restored_listed`: two
  notebooks of one name come back as Gamma and Gamma 2), and to the host (the Library reads its notebooks again).
- **Leaving mid-batch** (`batch_leave`). Every way out of Files the host has (Files closed, the Library left as Grimoire
  quits, updates or opens something else, the home folder lost or gone to) ends a batch at work first, with the App's
  part: its items go on for at most a second more (BATCH_LEAVE_MS), then it stops, each item not reached left where it
  is (each is moved whole or not at all) and the log says `files: batch stopped: k of n done`; then its end as any
  batch's (below), its staying notice cleared, home where it is now (`home_follows`: settings.ini never names a home
  folder that went to the trash) and a notebook put back passed to the host. `Browser::close` and `open` stop one too,
  for safety. Stop's items not reached are left the same way, with the same log line, but its toast does not count
  them (below).
- **The end** (`batch_end`). The items that went leave the rows at once (`entries_gone`); the folder is read again in
  its slices instead when an item was not the one listed. One toast: with one item, what its card would have said;
  with several, how many went ("Moved 5 items to grimoire/trash", "Restored 3 items."), or how many of how many and
  then one sentence for each reason the rest did not, counts only ("Moved 3 of 5 items to grimoire/trash. 1 is in use
  by an import. 1 changed since it was listed."; "%d is a font in use.", "%d could not be moved.", "%d could not be
  restored."). The counts add up: an entry that held nothing to put back (its item never left its folder) counts with
  the ones restored, and the items a batch stopped as Files was left did not reach with the ones that could not be
  moved or restored. A batch ended by its Stop says how many of how many went and nothing of the rest, kept by choice
  ("Moved 6 of 32 items to grimoire/trash.", "Restored 6 of 32 items."; a sentence still for each item tried that did
  not go). The selection ends.
- **Words** (Spanish in po/es.po; Polish and Japanese in English until translated): Select, %d selected, Select all
  and Select none (context `files`), Delete for good, Delete for good?, Delete %d item?, Delete (moves them to %s),
  Moved %d item to %s, Moved %d of %d item to %s., %d is in use by an import., %d changed since it was listed., %d is
  a font in use., %d could not be moved., Restored %d item., Restored %d of %d item., %d could not be restored.,
  Moving to the trash: %d of %d..., Restoring: %d of %d..., Files does not delete a link. Reused: Delete, Restore,
  Done, Stop (Live view's), Keep them, Cancel, Delete "%s"?, Delete (moves it to %s), Moved to %s, Restored to %s.,
  Importing now., File changed. Try again., Font in use., Couldn't move to trash., Couldn't restore., %d entry (%s)
  will be deleted for good.
- **Logs** (counts, no names): `files: N items selected go to the trash` (or `are put back`), `files: a batch of N
  items ended: N done, N held by an import, N changed, N fonts in use, N failed, N held nothing, N not reached`,
  `files: batch stopped: N of N done`, `files: N entries selected to be deleted for good`.
- **Runner**: the taps `files.select`, `files.card.select`, `files.sel.all`, `files.sel.delete`, `files.sel.restore`,
  `files.sel.purge`, `files.sel.done`, `files.sel.stop` and `files.card.purge`; the probes `files.selecting`,
  `files.selected`, `files.selected.names`, `files.marks`, `files.bar` and `files.batch` (docs/SIM.md).
- **Tests**: `browser.rs`'s unit tests (`only_the_rows_files_may_act_on_are_selected`,
  `delete_several_counts_what_stayed_and_why`, `a_batchs_toast_counts_and_never_names`,
  `the_trash_restores_several_and_deletes_some_for_good`, `the_selection_bar_and_its_marks_fit`,
  `selecting_refreshes_nothing_at_rest`, `select_all_holds_each_item_as_it_was`,
  `leaving_files_mid_batch_ends_it_with_the_app`, `stop_ends_a_batch_at_once`,
  `restore_several_puts_folders_back_first_and_counts_what_failed`),
  `library.rs`'s `a_files_batch_holds_the_keys_and_ends_as_the_library_is_left`, and the scenarios
  `files_57_select_pages` to `files_63_select_es_fit` (its batches made slow with `GRIMOIRE_FILES_ITEM_MS`, so a
  long one's staying notice and its Stop show, and its Stop is tapped), and `files_65_documents_select` (2.4, issue
  #484: in documents the Kindle's two folders refused with their card's words, Select all, three books with their
  sidecars moved and restored as three items, and all 32 of a folder stopped). A book's sidecar is never listed, so
  it is never selected beside its book and never counted twice: it goes in its book's item.

## Files: previews and the Covers view (2.2, issue #145)

Files' View chip shows a folder as its list or as Covers, a grid of previews (`browser.rs`, `bgwork_previews.rs`).
In 2.1 the sandboxed worker parsed only files the user put in Grimoire's folders or picked; Covers sends it the
PDFs, pictures and fonts of whatever folder is on screen, so what reaches it is held to the screen, and what it
may cost is held to a few seconds a file, behind every other job.

- **What reaches the worker**: only the files of the tiles on screen in Covers, a PDF, a picture (`.png`, `.jpg`,
  `.jpeg`, `.pgm`) or a font (`.ttf`, `.otf`), once their stats are in, and only when the cache has nothing for
  them (`CoverTiles::step`). A file is asked for once a visit (a folder entered); one whose job ended with nothing
  to show keeps its kind's icon for the visit. A screen turned away from takes its jobs still queued out of the
  queue (asked for again if it comes back); a new folder, the list, or Files closed takes all of them. The one job
  running runs on, since it is short: it ends by itself within one preview's time (below), its preview is kept for
  the next visit, and nothing has to kill a child and its worker. Nothing is asked for in the list, in the
  picker's pick mode, at Files' root or in the trash (which stay lists), nor in a session in which a sandbox step
  already failed. A folder past 5,000 entries keeps the listing's cap, and only its screen is asked for. Nothing
  of a file is decoded, sniffed or measured in the app or in the writer; with no worker to be had, nothing is
  previewed.
- **The job, `BgKind::FilePreviews = 9`**: one file a job, its path the file as listed
  (`<dev>.<ino>.<size>.<mtime>.<mtime_nsec>:<StoragePath>`, as the copy job's), never two of the same file, dropped at exit
  (`bg_detach_rest`: they were for the screen). The child opens the file again through `fsview`'s walk in place
  mode (no link, one device, never the notebooks; Grimoire's PDF copies and trash are read, as Files lists them),
  checks it is the file listed, makes none under the storage's free floor, and has ONE worker run make a 300 x 400
  gray preview, every record validated as the import and the font check validate theirs: a PDF's first page fitted
  on a white page (`pdfwork.rs` `R 1 300 400 1`, after the probe; the import's address space, the PDF mapped where
  the storage allows it, else read whole under its 64 MB cap; the file checked again once the worker is done), a
  picture fitted and turned upright by its EXIF (`picwork.rs`, read whole up to 64 MB, `PicPool::for_preview`: a
  pool that never decodes in the writer and gives a picture one run, no fresh worker's second try), a font's fixed
  sample (`fontcheck.rs`'s `T` command: the face opened as the check opens it, the sample's glyphs walked as the
  check walks a glyph, each draw held to the check's glyph limit, then "Aa" and "Abc 123" drawn centred in it; the
  font worker's limits). A sample is no check of the font: it reads and writes no verdict, a font that has not
  passed its check still waits for it, and the app draws no text with it (the tile is the worker's picture, its
  name in the UI's own face).
- **The queue's order** (`bgjob.rs` `rank`): a preview is never a job the user waits on by name. It runs behind
  what the user asked for (an export, a template's picture, a copy), the map layouts, the PDF mirror, an import
  (each of its slices, queued again as it ends) and a font check, and ahead only of compaction and the idle
  warm-ups of page previews; a full queue lets previews go before any of the jobs above them. So a screen of slow
  files never holds the one background child ahead of real work: a job that outranks previews waits behind the
  one preview that is running, for that preview's time at most. File previews do not use the second child.
- **A preview's time** (`preview_limit_ms`): the whole of one preview, from its worker's start (the handshake
  included) to its last record, by the monotonic clock: its kind's import watchdog (`sandbox.rs` `s1`: what an
  import waits for one record) divided by the most tiles a screen holds (ten, sideways on a Scribe): 3 s for a
  PDF's page (the import's page watchdog is 30 s), 6 s for a picture (60 s, and a second worker), 3 s for a font's
  sample (30 s a record). So a whole screen of files that each run to their limit holds the child no longer than
  one record of an import may. A file that needs longer has no preview. The numbers are derived, not yet measured
  on the Scribe (docs/TESTING.md). They are among the rules a mark is made by: the `.info`'s number
  (`INFO_NUMBER`) is bumped when one changes, and the files an older number marked are asked for again.
- **What a job ends with**, by the import's rule for what counts as a try (`pdfimport.rs`: a step the sandbox
  refuses or a worker that cannot be started counts no try; a worker that dies or stalls on a page is a strike,
  and the page is given up at the second): a preview; a "no preview" mark at once when the worker refuses the
  file (no file of its kind it reads, a password, a file over its cap: the same bytes give the same answer); a
  try on record (`once`) the first time a worker ends, lies, is ended by the filter or runs out of time on the
  file, and the mark only at the second time in a row, at another visit's job; or nothing at all when no worker
  can be had (a sandbox step failed, none started or answered, the filter ended one before it was asked
  anything), memory or room is short, the Kindle slept while the page was waited for, or the file changed since
  it was listed or while it was read (the next visit, with the file listed again, asks again). It ends 0 or 1
  only.
- **The cache**, `grimoire/.cache/files/<key>.pgm` and `.info` (docs/FORMAT.md), `<key>` the FNV-1a 64 hash of the
  storage path, the size and the time, so a changed file gets a preview of its own. Written by the job alone,
  atomically, the picture first and then the `.info` that says it is whole, never through a link; read by the UI
  with the plain-file read and a size limit, the `.info` parsed strictly and held to the file as listed (its
  path, size, time and kind: two paths whose keys meet never share an entry), the picture to the `.info`. The job
  takes an entry as there only by that same test, so a good `.info` beside a picture that is cut or gone is made
  again. A preview is a whole 300 x 400 page (120,015 bytes), so 64 MiB holds about 559 previews; marks and tries
  are a `.info` alone. After a job that wrote, the job tidies the cache (`tidy`): the names alone first (plain
  files by the listing's own word, no stat), and while they cannot be past a limit and no sweep is due, nothing
  more is read. **Previews of files that are gone** go with the sweep, sooner than the prune: once a day (the
  first job that writes when the last sweep is a day old) and whenever the cache is past a limit, each entry's
  `.info` is read and the entry dropped when the file it names is no longer there as it was (deleted, renamed,
  trashed, written over, or no longer reached by Files' walk); a sweep takes 2 s at most and goes on from where it
  stopped at the next job. Past 2,000 files or 64 MiB still, the oldest entries go (by when they were written),
  down to three quarters of each. Deleting the folder loses nothing.
- **The grid**: tiles of at least 440 x 520 px (nine upright, ten sideways on a Scribe), each a box of the
  preview's shape drawn pixel for pixel, the name under it, and under the name what the list's row says of an
  import (the Import place's statuses: waiting, the page an import is on, failed, imported). A tile shows the
  hourglass (`ui_tile_loading`) until its file's stat is in and while its preview is to come, then the preview, or
  its kind's icon for a folder, a file of another kind, a mark, or a job that ended with nothing. A tap and a hold
  act as on a row: a folder is entered, a file's card opens beside its tile. A tile drawn again under a press
  keeps its pressed look, so the lift leaves it plain. Memory: a screen's previews, about 120 KB each, dropped as
  they leave the screen.
- **A tile that comes back** (Next and Prev, Sort, Show, a rotation): `CoverTiles` keeps a preview's pixels only
  while its file is on screen, so a file that is back on screen is looked up in the cache again, never left as an
  icon. The lookups (a `.info` and a 120 KB picture each) run a slice a tick, at most 20 ms and one file at least
  (`CoverTiles::step`), never a whole screen at once on the UI thread.
- **How the panel is refreshed**: previews that arrive are never one refresh a file. The tiles that changed (a
  preview that came, a job that ended without one, a status) are drawn together (`Browser::tiles_due`): at once
  when the screen's set is complete (no file of it still to be looked up, no job of it queued or running), and
  until then at most once every 2 s (`COVERS_REFRESH_MS`) counted from the tiles' last drawing. Each time it is
  one Ui refresh of the union of those tiles, the mode a list's rows fill in with, as a refresh that fills in by
  itself (`app_invalidate_filling`): counted toward the cleaning Full like any Ui, and never itself promoted to
  it, so no whole-panel flash lands in the middle of a screen that is arriving; the next refresh a tap asks for
  is the Full instead. The platform hears that nobody asked for it (`display_unasked`). A screen of previews
  costs one refresh when they come within 2 s, and one more for every 2 s they take. Nothing is drawn under an
  open card: its close (and its opening) refreshes the tiles that changed meanwhile together with the card's
  rect, whichever row closes it (Cancel, or a picture's Use as template or Use as photo, `copy_in`).
- **The notice** "Making previews..." (`NoticeKey::Previews`, on the Library's screen that asked) stays while a
  preview the screen asked for is being made, from its first second on, as "Loading..." does; not while the
  screen's jobs only wait behind other work, whose own notice shows.
- **Logs** (docs/KINDLE.md): `bg: file previews of a file (pid N)`, then `file previews: a pdf|picture|font made in
  T ms (the worker's peak N kB, this job's M kB)`, `... has no preview (refused|slow|ended), marked`, `... gave no
  preview (slow|ended) ...; one more try at another visit`, `nothing made (<why>)`, `N preview(s) of files that are
  gone or changed dropped from the cache`, and `the cache pruned: ...`; never a name.
- **Tests**: `bgwork_previews.rs`'s unit tests (the key, the `.info` parsed strictly, the prune's plan, a preview's
  time and the `.info`'s number); `app.rs` (a filling refresh is counted and never the Full);
  `rust/tests/test_file_previews.rs` (a PDF, a picture and a font through the worker, refused files marked at once,
  a hang or a death a try and then the mark by one worker run within the preview's time, a changed file, an entry
  that does not read made again, a font's preview no verdict, the sweep of files that are gone, the prune, no
  preview under the free floor, the queue's order, no worker writing nothing); `test_fontcheck.rs`'s sample and its
  glyph limit; `test_picwork_fallback.rs`'s worker-only pool; `test_browser.rs` (only the screen's files asked for,
  a tile that comes back read from the cache in slices, the tiles that changed drawn together, tiles under a card
  closed by Cancel or by its copy, and under a press; the picture pick a list that asks for nothing);
  `test_store.rs` (`files_view`); the scenarios `files_8_covers` to `files_13_covers_import` (the view, each way
  back, a card over arriving previews, the refreshes a screen costs counted from `display.presents`, slow files,
  the Import place's statuses) and `files_14_covers_use_as` (a picture's card closed by Use as template over
  arriving previews); and CI's Linux job, a preview of each kind and a filter kill in the real sandbox
  (`test_sandbox_linux.rs`). docs/TESTING.md has the Scribe's check.

## Files: home (2.2, issue #160)

The place the main menu opens at: the Library's top unless the user sets a Library folder or a folder of the
Kindle's storage shown in Files. `home.rs` reads the setting; the Library (`library.rs`) opens there and keeps it;
Files (`browser.rs`) has the rows that set it and the home folder as the top.

- **The setting**, settings.ini `home=`: absent, empty or `notebooks` is the Library's top (no line is written for
  it); `notebooks/<folder>` is a Library folder by its path (`notebooks/School/2026`); `files/<path>` a folder of
  the storage by its path from the storage root (`files/documents/Planners`). `Home::parse` takes these shapes
  alone: under 608 bytes (`HOME_MAX`, `FS_PATH_MAX` + 8), in UTF-8, with no control character, no absolute path and
  no empty, `.` or `..` part (a Library folder as `store_folder_valid` takes one, a storage path as
  `StoragePath::new` takes one, never the root). Any other value names no home. No file or folder is looked at to
  read the line.
- **What it names is resolved one way only.** The line is anyone's to write (the user, another program, another
  version; Grimoire runs as root). A Library folder is a name looked up in the Library's own list (`folders`, as
  `reload` reads it), never a path on the storage. A folder inside Files is reached only through Files' walk
  (`FsStorage::folder`: each part opened from the one before with no link followed, on the storage's device, in no
  refused place, not Grimoire's notebooks, never the storage's root, and never the trash or anything in it, which
  is known by the trash's identity), and Files enters it as a tap would (`Browser::enter_home`). Nothing joins the
  value into a path and opens it, and nothing is listed, read or made at a home that fails: `home_files` walks to
  it (`home_folder_there`) before Files is opened.
- **Where Grimoire opens.** The main menu opens at home as it comes in front until it is used in a run
  (`LibraryState.home_pending`, which the first contact, gesture or key action on the Library ends): at the start,
  and again when a notebook KOReader opened at the start closes. After that it comes back as it was left: closing a
  notebook returns to the Library where the user was, as before (a notebook opened from Files returns to the
  Library, as before). A Library folder that is home opens the Library in it; a home inside Files opens Files there
  (place mode, whether or not the Files card is shown) over the Library's top. A home inside Files waits for What's
  new (open over the Library at the first start after an update: its closing goes home) and, once, for the notebook
  KOReader hands over (`app_handed_over`): that notebook opens over the Library's cards as before, which the PDF
  hand-over's own opening needs, and home opens when the main menu next comes in front. A hand-over that opens no
  notebook (a page that did not open, a book that failed at once) does not hold it: home opens as the start ends
  (`library_handover_tried`). A start's first screen at a home inside Files in the Covers view asks for no preview
  until the user first reaches the main menu (a contact, a gesture or a key's action): the cache is read, and a file
  it has nothing for shows the hourglass (`CoverTiles::hold`, `Browser::hold_previews`); then the previews are asked
  for as when the folder is opened by hand. With no home set the start
  is the plain reload it was, with the same screens and refreshes.
- **Gone or refused.** A line that names no home (`Settings.home_refused`, as settings.ini is read), a Library folder
  not in the list, or a folder the walk does not reach as one that can be home: the Library's top shows, with one
  toast, "Home folder not found." (the screen does not say why), and home is Notebooks again in settings.ini at
  once. The value is not kept, unlike `files_sort`'s (which a later version may have written): kept, it would be
  tried and said at every start, and for a Library folder that is gone the one Reset row in reach would be Files'
  Go to sheet, behind a card that is hidden by default. Only a folder gone or refused is put back so: a walk that
  failed on a read error (`FsErr::Io`, `home_folder_check`) keeps the setting, and the Library's top shows for that
  run with the same toast and the error in the log. A home that goes away while Grimoire runs (over USB) stays set
  until Grimoire next goes there. A Files screen that shows it gives way as it is next used: a tap on a folder in it
  (its row, its card's Open, a part of the path bar) says "Couldn't open folder." and a card's act "File changed.
  Try again.", and either reads the folder shown again, which, gone, gives way to the nearest folder above that
  opens (`folder_failed`, `changed_since`, `reread`); Esc there goes up the same way, without asking "Exit
  Grimoire?", once the home folder no longer opens as a home (it is walked again on the key: a folder gone, or a
  link in its place; `Browser::at_home_root`). Until then its rows are as they were listed. The next start, the
  `home` action or the Go to sheet's Home row finds it gone, as above.
- **Set and reset.** Files' Go to sheet has a first row, "Home: %s" (Notebooks; a Library folder by its own name; a
  place of Files' root by the place's name, any other folder by its own), that goes there. After its folders comes
  Set as home, for the folder shown, unless it is home already or can never be (the storage's root, the trash, a
  folder whose path settings.ini could not keep as it is: `home_folder_ok`), then Reset home to Notebooks while
  home is anything else, then Cancel. A folder's card in Files has Set as home, or on the folder that is home Reset
  home to Notebooks in its place (before Rename and Delete). A Library folder's menu has the same row (before Remove
  folder): the Library has no Go to sheet, so the folder that is home resets from its own menu. A folder set from
  Files is walked again before it is kept ("Couldn't open folder." when it no longer opens), and a card's folder is
  checked again first ("File changed. Try again."). Nothing is said: the rows read the other way afterwards. When
  the screen has no room for every row, the Go to sheet leaves folders out from their end and keeps its Home row,
  its home rows and Cancel. A picker offers none of it. A Set folder as home row on a file's card was left out: the
  Go to sheet's row does the same for the folder shown, with one string fewer.
- **The home folder as the top.** In Files at the folder that is home the header has no Back button (the title
  stands at the margin, as the Library's does), and Esc, or a Back key, asks "Exit Grimoire?" over Files as at the
  Library's top while the folder still opens as a home (`files_back`; while the question is up its answers and its
  keys are its own, `files_in_front`, and
  Files neither draws nor ticks under it). The path bar still leads up, and a folder inside home has Back, which
  leads to it. A Library folder that is home keeps its Back button (with no path bar in the Library it is the one
  way up), and Esc there does what that button does: it goes up, and "Exit Grimoire?" is asked at the Library's top
  as always. From a home inside Files the path bar's Files and the root's Back lead to the Library; the Go to
  sheet's Home row, the `home` action and the next start lead back.
- **The `home` action** (109, no default key) goes home from the Library and from Files: out of Files (or a picker)
  for the Library's top or a Library folder; to the home folder inside Files, without leaving Files when it is up.
- **A rename takes home along.** A rename of the home folder, or of a folder it is in, done in Grimoire puts home
  where that folder is now: Files' Rename (`home_follows`, after `rename_to`) and the Library's Rename folder, Move
  folder and Merge, Merge into it or Keep both under its new name (`home_follow`). A folder whose name only begins
  the same is another folder, and a new path settings.ini could not keep leaves home as it was, to be found gone.
- **A delete in Grimoire puts home back to Notebooks**, at once and with nothing said beyond the delete's own words:
  Files' Delete of the home folder or of a folder it is in (`trash_card`, then `home_follows`), and the Library's
  Remove folder on the folder that is home. A Restore in Files' Trash puts the folder back, not home: it is set
  again by hand. (A folder removed or deleted outside Grimoire is found gone, as above.)
- **Logs**: `home: the home folder was not found: home is Notebooks again`, `home: the home folder could not be read
  (<error>): the Library's top for now, home kept`, and as settings.ini is read `settings: home= names no home (N
  bytes): Notebooks`; never the value, which may hold a name.
- **Strings**: Home: %s, Set as home, Reset home to Notebooks, Home folder not found. ("Notebooks", "Couldn't open
  folder.", "File changed. Try again." and "Exit Grimoire?" were there.)
- **Tests**: `home.rs`'s unit tests (the shapes and the value each is kept as, hostile values, the walk on a tree with
  links in and out of the storage, a file, the trash, Grimoire's notebooks, refused and hidden folders, other
  spellings of them, a name with a control character); `test_fsview.rs`'s refused folders by identity and parts
  ending in a dot or a space; `test_store.rs` `home_key`; `browser.rs`'s (the Go to sheet's and a folder's card's
  rows, a folder home cannot keep, entering home only through the walk, no Back at home, the Go to sheet's rows
  sideways, a rename and a delete in Files); `library.rs`'s (opening at home in each kind of place, gone or refused
  with one toast and the line gone, a read error that keeps it, home until the main menu is used, the action and
  Esc at home, the Exit question with nothing of Files drawn under it, a Library folder's menu and its Remove
  folder, Files' rows through the Library, What's new and KOReader's hand-over, a rename, a move and a merge);
  `test_sec_invariants.rs` `files_home_is_told_as_it_is`; and the scenarios `files_*_home_*` from
  `files_19_home_set` (set, a restart, reset and its save, gone, a link, a `..`, a Library folder, its rename and the
  start there, a folder's card in Files, its rename, the start there and its delete, a notebook closed, Spanish in
  Gothic and Classic with every text checked for fit, the home folder gone or swapped for a link while it is shown,
  the path bar after the home action, KOReader's PDF hand-over, a hand-over that opens nothing, a gone home at a
  KOReader start, the Files card hidden, What's new, the Exit question through a turn and a sleep, and a start in
  Covers). docs/TESTING.md has the Scribe's checks.

## Text notes (2.4, issue #405, Phase 0; Rust only)

A text note is a plain `.md` or `.txt` file on the Kindle's storage, typed and read on its own screen,
`ScreenId::Text` (`textnote.rs`). The file stays plain text, the markdown in it visible as typed: the screen styles
each line, it never rewrites one. Three modules: `textedit.rs` is the engine (the text, the caret, the selection and
the layout, no screen), `notemd.rs` reads a line as markdown, `textnote.rs` is the screen.

- **Opening.** Files lists `.md` and `.txt` files as text rows (`RowKind::Text`, Show or not, never in a picker)
  outside Grimoire's own folder and in its `notes`: Grimoire's other folders hold their own kinds, and the
  `README.txt` each was made with is no note (there a text file is another file, as before). A tap on the row
  opens the note; its card says "Text", its size and date, and offers Open (and Rename and Delete where Files
  writes). The bytes are read through the walk (`Browser::read_text`: no link on the way, a plain file, at most
  256 KiB and one byte, a longer file refused with "File too large to open."). The note may write the file only
  where Files' Rename may (`FsStorage::can_write`: inside Grimoire's folders for the user's files, `notes` among
  them); anywhere else, and a file that is not UTF-8, it opens read only, its title saying so. A file with CR LF line
  breaks is edited with LF and written back with CR LF.
- **New text note** is Files' one header button (a plus, Files only, never a picker). It makes `grimoire/notes` when
  it is not there (a real folder: a link there is not followed) and an empty `Note YYYY-MM-DD.md` in it (then
  `Note YYYY-MM-DD 2.md` up to ` 99`), taken with `O_EXCL` so nothing is ever replaced, and opens it. A new note
  left with nothing typed is removed as it is left. `notes` is in fsview's write allow-list (`OWN_WRITABLE`,
  `write_zone`), so Files renames, deletes and restores notes as it does the other folders' files, and the root
  lists it as the Notes place once it is there. Back from a note opens Files again at the folder it was opened
  from (`library_files_return`; the Library reopens Files as it enters), a place's folder entered as its row is.
- **The engine.** `TextBuf` holds the text (at most 256 KiB, `TEXT_MAX`; control characters but line breaks and
  tabs are dropped as text comes in, typed or pasted), the caret and the selection's anchor, always on character
  boundaries. The wrapper is its own, greedy, returning byte spans: a line breaks after a run of white space and
  between wide characters (kana, CJK), its trailing spaces hang past the edge, and a word wider than the line is
  split between characters. It is linear in a paragraph's length (`wrap`): each break opportunity is found once, a
  word is measured at most at the end of one line and the start of the next, one of more bytes than its line has
  pixels (and 256, `LONG_WORD_BYTES`) is split without being measured whole, and a width costs the markdown spans it
  meets, found by a search (`NoteShaper::width`), so a paragraph as long as a note may be lays out at open and after
  each key in time linear in its length. The layout is kept per paragraph (`TextLayout`): an edit says which bytes before it
  and after it stayed (`take_damage`), and only the paragraphs it touched are laid out again (a theme, a font or a
  width changed lays out all). A paragraph's format is read with the one before it (`Shaper::format`'s `prev`: a
  code fence open above it); when the last paragraph an edit laid out leaves the one after it differently
  (`Shaper::same_after`: a fence opened or closed), the paragraphs after it are formatted again in turn, each laid
  out again only when its format changed, up to the first that leaves the rest as they were. A caret at a soft wrap belongs to the line it ends (`at_end`) after End, else to the
  next; Up and Down keep the x the caret had (`goal_x`) through shorter lines, Up on the first line goes to the
  start and Down on the last to the end.
- **Keys.** A paired keyboard types into the note ahead of every keyboard and shortcut (`textnote_key`, called in
  `app_event_screens` before `app_text_key`): the characters as every keyboard types them (`keyboard_key_input`),
  Enter a line break, Tab and Shift+Tab (below), Backspace and Delete, the arrows, Home and End, Page Up and Page
  Down, Shift selecting, Ctrl or Alt (Option) with Left and Right by word, with Backspace and Delete a word (Cmd
  too), Meta alone (Cmd, a PC's Windows key) with Left and Right to the visual line's ends as Home and End, with Up
  and Down to the note's ends, Ctrl (or Cmd) with Home and End to the note's ends, with A, C, X and V, with S a save,
  with Z undo and with Shift and Z or Y redo, with B and I bold and italic, with F the find line (Ctrl with Alt,
  AltGr, is none of these). docs/SHORTCUTS.md lists them. Esc closes the on-screen keyboard (or the find line) when
  it is up, else leaves the note. Any other key goes on to the shortcuts, where only Back
  acts on this screen. A held key repeats as the on-screen keyboard's delete does (`KB_HOLD_MS`, then every
  `KB_REPEAT_MS`, at most `KB_REPEAT_BATCH` a refresh, waiting while the last fast refresh is on the panel): its
  press starts the hold, its release (`textnote_key_up`) ends it, and so do another key, sleep and the power key.
  hidkeys drops the kernel's own repeat, so this is the only one.
- **Undo** (`History`, textedit.rs). With its journal on (a writable note), `TextBuf::replace_selection` notes each
  change (where, what it took out, what it put in); after every edit the screen hands the notes to
  `History::record` with the caret and selection from before it, so a key, a tap on a task's box and the on-screen
  keyboard's line all go through the one history. A step is one edit, except that a run of typing at the caret goes
  on in one step until a pause of `UNDO_PAUSE_MS` (1 s, the key's own time), a caret move (`seal`: every move key,
  a tap, the pen), or a word begun after white space; a run of Backspace, or of Delete, is one step the same way. A
  selection typed over starts a step the word typed after it joins; a paste, a cut, Enter (a list's marker or its
  end too), Tab, Shift+Tab, Ctrl+B and Ctrl+I (each one step however many lines it changes: their replacements are
  the step's changes), a word deleted, a selection deleted and a box checked are steps of their own. Undo takes a step's
  changes back newest first and puts the caret and selection back as they were before it; redo makes them again
  and puts them as they were after it; a new edit drops the redo steps. Each change is checked against the text
  before it is applied, and a history that no longer matches is dropped (never in use; no panic). The history is
  bounded by bytes, `UNDO_MAX_BYTES` = 1 MiB (four notes), counting each step's text and a fixed cost per step and
  change: the largest step, a full note pasted over a full note, is half of it, and the oldest steps go first. Saved
  follows the steps: each has an id, a save marks the current one (`mark_saved`, which also ends the open step), and
  after an undo or a redo the note is dirty only when the current id is not the marked one, so undo back to the
  written text writes nothing. The history is dropped as the note closes; a read-only note keeps none.
- **Shortcuts off (provisional).** On the Kindle a paired keyboard is read only while Settings > Shortcuts is on.
  While a note is open it is read whatever that says (`input_shortcuts_enable(true)`), no shortcut acting (they
  stay off), and the setting is given back as the note is left. docs/BACKLOG.md asks the owner to confirm this.
- **The on-screen keyboard** is the single-line one every name is typed on, used as a line to compose (no keys
  sent one by one): the header's keyboard button opens it empty. Its Done puts the line in at the caret followed by
  Enter's line break (a list's marker carried on) and stays up, empty, for the next line: Done in every other
  keyboard means "this text is finished", and here a finished line is the closest thing to it. Its Cancel, Esc and
  the button again close it, putting in first what is still on its line, without a break, so nothing typed is lost.
  A paired keyboard still types into the note while it is up.
- **Pen and finger.** A tap puts the caret at the nearest character boundary of the line under it; a tap on a
  task's box checks or unchecks it; the pen dragged selects (with Shift held, a pen tap extends the selection); a
  finger swiped up or down more than 150 px turns a screen of the note, the caret left where it is (Page Up and Page
  Down take it along, to the same x).
- **Markdown, as typed.** `#` to `######` and a space are headings, in the bold face, levels 1 to 3 at 1.6, 1.3 and
  1.15 times the text's size and the rest at its size; `- `, `* `, `+ `, and a number with `.` or `)` and a space
  are list items, their later lines indented to the item's text; an item whose text starts with `[ ]` or `[x]` is a
  task, its box drawn as a box (each of its three characters a third of what `[ ]` measures, so checking it moves
  nothing), and a tap on it changes the one byte between its brackets, the caret staying where it was. `**bold**`
  pairs (their text not starting or ending with white space) are in the bold face. Every marker stays on screen, in
  a lighter gray (0x80), so what the caret moves over is what is seen. Italic is not styled: no built-in family has
  an italic face. Enter after an item's marker starts the next line with the same marker (a number one more, a box
  unchecked); on an item that holds nothing but its marker it removes the marker, ending the list.
- **Code and rules** (issue #453). A run of backticks opens inline code and the next run of exactly as many closes
  it (a run with none to close it is text); code comes before bold, so `**` inside it is text. A code fence is a
  line of three or more backticks or tildes, no more than three spaces in (a backtick fence's info string holds no
  backtick); it is open until a line of at least as many of the same character with nothing after it, or to the
  note's end. Inside a fence nothing is markdown: a `#` line is no heading, a `- ` line no item (Enter carries no
  marker there), a box no box. Code is drawn in the fixed face (Terminess, whatever the font; bold where what holds
  it is), its backticks and fences as markers. Three or more of one of `-`, `*` and `_`, spaces between them or not,
  and nothing else, is a rule (before a list item: `* * *` and `- - -` are rules), its marks kept in gray and a line
  drawn from after them to the line's end. Setext headings (a `---` under a line) are not read: that line is a rule.
- **Indent and emphasis** (issue #453, `md_indent` and `md_emphasis`, pure functions that return the replacements
  and the selection after them). Tab on a list item or a task (with nothing selected; inside a fence a line is
  neither), or with text selected, puts four spaces at the start of each line touched but an empty one; anywhere
  else Tab types four spaces. Shift+Tab takes a tab, or up to four spaces, from the start of each line touched. A
  selection that ends at a line's start leaves that line out; each end of the selection goes along with its text
  (one inside spaces taken away goes to the line's start). Four spaces nest a child under `- ` and under a number of
  up to two digits. Ctrl+B (`**`) and Ctrl+I (`*`) act on each line's part of the selection, past a list's, a task's
  or a heading's marker and without the white space at its ends (emphasis holds none there): when every part is
  wrapped already (the marks just outside it, or its own first and last characters: bold two stars or more on each
  side, italic one or three) the marks go, else each part not wrapped is wrapped; the selection stays on the text.
  With nothing selected the marks go in as a pair, the caret between, and an empty pair around the caret goes.
  Nothing is done when the replacements would take the note past `TEXT_MAX`.
- **Find** (Ctrl+F, issue #453). The on-screen keyboard opens as the find line (titled "Find"), holding the
  selection when that is text on one line, else what was found last, all of it selected. While it is up a paired
  keyboard's keys go to it (`find_key`: the keys that type and edit text through `app_type_text`, as every keyboard
  takes them), so nothing meant for the line edits the note. The note is compared folded (`fold`: each character's
  lower case when that is one character of as many bytes, so a match's place is its place in the note), kept with
  the edit count it was made at. Typing finds from the selection's start (a match there stays); Enter, F3, Ctrl+G and
  the keyboard's Done find from its end, with Shift back from its start, round past either end; one pass counts the
  matches (the runner's `textnote.find.count`). The match is selected, kept on screen, and ends the undo step typing
  was making. With none the selection stays and the existing "No matches" toast shows, once for what the line holds
  (again at each next or previous). Esc or Cancel closes it, the match left selected. A read-only note is found in
  too. The note's lines and the keyboard's key refresh separately (`app_keyboard_pointer_split`), as the notebook's
  Find sheet does.
- **Refresh.** The screen keeps each visual line as drawn (its text, styles, caret and selection); a key draws again
  only the lines that differ, clearing each row before its glyphs (the font's blit is a lerp, not darken-only) and
  clipping to it, and refreshes each run of changed lines with one fast (DU) refresh of its own (`app_invalidate`
  and `app_flush` per run). Once typing pauses for 900 ms (`KB_SETTLE_MS`'s) one grayscale refresh covers what the
  fast ones drew. Measured in tests/scenarios/text_3_keys.qs: a character typed is one fast refresh of its line
  and then one grayscale refresh of it; a line break is one fast refresh of the lines from the caret's down, then
  one grayscale. The whole screen refreshes only as the note opens, and as the keyboard opens or closes.
- **Saving** is atomic (`write_file_atomic`: a temporary file, fsync, rename), 2 s after the last edit, and on
  leaving, at sleep, at a wake Grimoire did not see the sleep of, at the power key, at the 4 s hold that leaves
  Grimoire and at every shutdown (`app_shutdown`). A save that fails is tried again every 10 s, said once; Back on
  a note that cannot be written says so once and leaves at a second Back within a minute. The path is the one the
  walk read; the rename replaces whatever stands at the name rather than writing through it.

## Darker lines in imported PDFs (2.2, issue #173)

Faint planners read poorly on e-ink. An option darkens the lines of a PDF as it is imported: a gamma on the gray
pages, as KOReader's contrast darkens a page it draws. `pdfwork.rs` has the levels and the arithmetic; `pdfimport.rs`
carries the level from the UI to the notebook; `library.rs` and `settingsmenu.rs` have the row; `annotate.rs` and the
KOReader plugin carry the reader's contrast.

- **The levels**, `pdfwork::Gamma`: Off, Medium (1.5) and Strong (2.0). Each level of a gray page becomes 255
  (level / 255)^gamma, rounded to the nearest whole level, from a table computed in whole numbers (2.0 is
  round(v^2 / 255), 1.5 is round(sqrt(v^3 / 255))), so every build makes the same bytes and neither ever falls on a
  half. White stays white and black stays black.
- **Gray pages only** (the owner's ruling of 2026-11-17). The writer applies the gamma to the gray page it already
  holds (`darken`, after `Session::render` has settled the page gray or colour): no new parse of the PDF, no new
  decode, and the worker and its protocol are unchanged. A page kept in colour is left exactly as it is, and a page
  with gray and colour on it is a colour page. At Off nothing is applied: the pages, the card's thumbnail, the
  notebook's files and the import's screens and refreshes are those of an import before 2.2, byte for byte
  (Settings > System has one row more). Blank pages (a page whose worker died twice) are white at every level.
- **Where it lives**: one setting, settings.ini `pdf_gamma`, the last row of Settings > System, "Darker lines in
  imported PDFs: %s", which opens a list of the three levels as the eraser's row does, in one column so that they read
  in their order, Off, Medium, Strong (`draw_pick_cards`). It is the smallest place every way in can follow: the
  import folder's scan (which asks nothing), Files' Import and New notebook's From a file..., and KOReader's
  hand-over. The app gives it to `pdfimport` at the start and when it is picked (`set_darker`).
- **The level travels with the file.** The UI decides it as it queues a file and writes it into the file's mark
  (`gamma=`): the setting, or a level of the caller's own through `pdf_import_queue_at` (KOReader's request). A pick
  that waits for the lock keeps its level until a later scan queues it, and a file whose mark is lost is drawn at the
  setting. The first slice keeps the level in the import's state, so every slice, a resume included, draws at it.
- **Kept with the notebook**: one `gamma=` line in its `source.ini`, after the file record, a line only away from Off.
  annotate.rs and every version since 1.1 write the lines of `source.ini` they do not know back as they were, so the
  line stays through KOReader's version 1 pages, an older version's saves and a raw zip. A fill draws the pages it
  adds at its notebook's own level (`gamma_among`, read when the fill is decided), whatever the setting or the
  request says: a notebook made before 2.2 or at Off has no line and is filled at Off, as its import drew it. A
  notebook KOReader made (version 1) has no line either and is filled at Off, though KOReader drew its pages at the
  reader's contrast: where that was darker, the pages a fill adds are lighter than KOReader's. The same PDF again
  with every page is "PDF already imported." at any level: a PDF already imported is not drawn again by a change of
  the setting.
- **Read strictly**: settings.ini, a mark, an import's state, a notebook's `source.ini` and KOReader's request each
  say a level as `1.0`, `1.5` or `2.0` (`Gamma::parse`), and any other value is no gamma. settings.ini writes an
  unknown value back as it was, as it does `files_sort`'s.
- **KOReader**: the version 2 request (`file=`, the PDF by its path) gains `gamma=`, the reader's contrast as darker
  lines. KOReader's contrast is a gamma on the page, the one version 1 drew KOReader's pictures at; the plugin sends
  `1.5` for a contrast from 1.25 and `2.0` for one from 1.75, and no line for any other (KOReader's own 1, a lighter
  page, which Grimoire does not draw), so Grimoire's setting decides then, as it does for an older plugin. A request's
  line wins over the setting, and a fill still draws at the notebook's own level. Version 1 is unchanged. From the
  file browser (Open with) the plugin reads the contrast the reader would open the book with: the book's own, else
  the default set for books, else KOReader's. A KOReader before 2023.10 kept a book's contrast as its `gamma`
  setting (its `kopt_contrast` then held 1/contrast) and the default as 1/contrast, until it moves them itself (a
  book's `gamma` when the book is next opened, the default by its one-time move of 20230901,
  `last_migration_date`); the plugin reads them as KOReader does until then, a book's `gamma` first and a default
  not yet moved turned back, so Open with draws (version 1) and asks (version 2) at the reader's contrast there too.
- **Not darkened**: Files' previews of a PDF (they show the file), and the pages KOReader draws (Annotate this page,
  Open this book by version 1), which come at KOReader's own contrast. Template pages made from a PDF (issue #172)
  do not take the level either: the setting is the import's, and a template is paper under the ink.
- **Logs**: `import: <id>: darker lines: its gray pages are drawn at gamma 1.5 (the import's)` (or `its notebook's`
  for a fill), and `book: the request asks for darker lines at gamma 2.0`; the plugin's crash.log line ends `with
  gamma=2.0`. Never a name.
- **Strings**: Darker lines in imported PDFs: %s, Darker lines in imported PDFs, and Off, Medium and Strong in the
  context "darker lines".
- **Tests**: `pdfwork.rs`'s unit tests (each level against the formula, Off byte for byte, a colour page and a mixed
  page untouched, only the three values read); `pdfimport.rs`'s (the state's and the mark's line);
  `test_pdf_darker.rs` (each level's pages are the pages at Off through its table, a colour page's picture the same
  file at every level, the level a pick, a pick of a level of its own, a pick waiting for the lock and one waiting
  for a copy of its PDF were queued at, a fill at its notebook's level both ways, the same PDF again, the
  notebook's line read strictly); `test_store.rs`
  `pdf_gamma_key`; `library.rs`'s row test; `test_annotate.rs` and `test_koreader_pdf.rs` (the request's line);
  the plugin's stub test; the scenarios `z_pdf_darker_*` and `y_koreader_pdf_darker_*`. docs/TESTING.md has the
  Scribe's checks.

## PDFs as templates (2.2, issue #172)

A PDF in `grimoire/templates` (copied in over USB, or by Use as template on a PDF's card in Files) gives one template
a page. `bgwork_tplpdf.rs` makes the pages, `bgwork_template.rs` lists them, `tplsheet.rs` shows them.

- **Only the worker parses the PDF.** A PDF's pages are drawn by the sandboxed PDF worker an import uses (the same
  exec, filter, limits and record grammar, validated by the same `Session`), and the writer and the UI never parse
  PDF syntax. The job opens the PDF once, with no link followed, as a plain file of the templates folder, and that
  open file is what the worker reads. With no worker to be had (a sandbox step failed, none starts, or one without
  the sandbox's steps where the sandbox is required) nothing is drawn and nothing is marked: the PDF's tile waits, as
  a picture's does, and the next look tries again. A sandbox step that fails marks the session broken, the UI's too:
  the job's child ends with status 4 (`CODE_SANDBOX`), which bgjob.rs turns into the UI's mark, as an import's progress
  record and a font check's status 4 do. A session marked broken queues no PDF's job until Grimoire starts again.
- **The stored form** (docs/FORMAT.md, Template PDFs): in the folder's cache, under the key its previews already use
  (the FNV-1a hash of the PDF's name, size and time), `<hash>.pages` holds the page count, and each page is a picture
  of the Kindle's page size, `<hash>-p<nnnn>.png` (gray, or RGB for a page with colour, as the import keeps them),
  with its `.key` and its preview `.pgm` beside it, written in that order (the preview says the page is made), or
  its `.bad`. These files are written only inside Grimoire's own templates folder, into a cache folder reached with
  no link on the way, as the previews job writes its own (`write_quiet`, `store_write_pgm`, `write_file_atomic`:
  a temporary name, fsync, rename). No file of the user's is written, renamed or replaced, and no name is made from
  the PDF's: the tiles' names are labels, never files. What removes entries of the cache (a PDF's own, and the sweep
  of files that went, the previews job's too) looks for a link on the way again right before it lists the cache, so
  a link put there since the job began is never followed by a removal: the window is that one listing.
- **A page is a picture template.** A page's tile has its picture's path, and from there it is a template as any
  picture is: `template_install` takes its key from its `.key` and queues its picture for the notebook's page size,
  made by the picture worker from the page's PNG (`make_template`). Picking a page, drawing it and opening a notebook
  on it never read the PDF again; the PDF can be gone by then. The PDF itself is never a picture: whatever the cache
  holds under its own name it has no preview or key of its own (`preview_of`), so its tile is never ready,
  `template_install` refuses it, and a notebook's picture job refuses a PDF, so the picture worker is never handed one.
- **When.** The scan that looks at the folder (`template_scan`, as the Templates sheet opens) queues a job for each
  PDF with work left (at most `TEMPLATE_PDF_QUEUE_MAX`, 8, a look): `BgKind::Template` with no notebook and the PDF's
  path. It ranks behind imports and font checks, with Files' previews, first queued first run (bgjob.rs `rank`), and
  runs in slices as an import does (`SLICE_PAGES` pages or `SLICE_WALL_MS` a slice, looked at before a page, never
  between the tries of one): a slice that leaves pages ends with `CODE_MORE` (3) and is queued again behind whatever
  ranks higher, so a picture picked meanwhile waits for one slice at most. Each slice asks the worker for the page
  count again and goes on from the pages made. Jobs still queued when Grimoire ends are dropped, as Files' previews
  are: the next look queues them again. A look that finds in the cache the count of a PDF no longer in the folder
  (deleted, renamed or changed since) queues the folder's previews job, which sweeps that PDF's entries.
- **Limits.** The templates folder's 16 MB (`TEMPLATE_MAX_BYTES`, a picture's), `TEMPLATE_PDF_MAX_PAGES` (50) pages,
  the import's worker limits (its address space for the file, its CPU, the page watchdog, band mode under little
  memory), and the free-space floor before every page (room for a page before its worker is asked, and for its
  picture and preview before they are written). A PDF over the page limit is no template as a whole and is never cut
  to its first pages: its count is in the log, and the sheet shows its one tile crossed out (The sheet, below).
  The sheet takes at most `TEMPLATE_PDF_TILES_MAX` (200) tiles of PDF pages in all, four PDFs at the page limit (each
  tile is looked at when the sheet reads the folder, and every 1.5 s while one waits, so many long PDFs must not slow
  it): the PDFs are taken in the order of their names, and one that would take the sheet past the cap (its page
  count, or one tile while its pages are not counted) is left out whole, as one tile the sheet cannot use, with no
  job queued for it; the log says how many.
- **What a failure costs.** A PDF that is empty, over 16 MB (marked before any worker starts), that the worker
  refuses (no PDF Grimoire reads, a password, no page), whose worker lies, whose worker ends or stalls twice while it
  is opened, or none of whose pages draws, is marked bad as a whole, as a picture is (`<hash>.bad`, and what was made
  of it goes). A page the worker cannot draw is marked alone (`<hash>-p<nnnn>.bad`), and so is a page whose worker
  ends or stalls twice on it (a fresh worker tries it once more; a stall right after the Kindle slept is tried again
  with no strike, as in an import); `DEAD_PAGES_MAX` (2) pages marked so make the whole PDF no template. No worker, no
  room, the writer out of memory for a page's pixels (no strike either), a write that failed: nothing is marked.
- **A file changed while its pages are made.** The job checks before it keeps the count and before it keeps each page
  that the open file is unchanged and still the plain file at the PDF's name (device, inode, size and time to the
  nanosecond), and its cache entries are keyed by the file it opened. A PDF written over, or another file put at its
  name, while its pages are made: no page of it drawn after the change is kept, what was made of it goes, nothing is
  marked, and the next look makes the pages of the file as it is then.
- **Never an import by itself.** The import watch reads `grimoire/import` alone, and the template job writes only its
  cache: the template job never makes a notebook of a PDF in the templates folder, never moves it, and never puts it
  in the import folder. The user may still import one by choice: Import as notebook on its card in Files makes a
  notebook of it, as it does of any PDF there.
- **The sheet.** Until its job has counted the pages a PDF is one waiting tile under its name. When the sheet sees the
  count (when it looks for previews: as a job ends, and every 1.5 s while one runs) it reads the folder again, as
  after a copy, and the PDF's pages take its place, a tile a page named after the file and the page ("Planner p. 3",
  the Pages view's "p. %d"; the file's name is cut short before the page's part when both do not fit). Never under a
  contact: a count seen while a pen or finger is down on the sheet is read after the lift. A PDF before the page in
  view taking more places does not turn the sheet away: the tile the page was anchored on stays in view (the page
  that holds it now). The pages' tiles fill in
  as their pictures are made. A PDF's tile the sheet cannot use stays crossed out in its place at every opening (the
  tile a picture found unusable while the sheet is open has): the whole PDF's when it is refused (over 50 pages, over
  16 MB, a password, no PDF) or past the tiles PDFs may give, and a page's that is marked, so the user sees which file
  or page is not used even while other templates are offered (no string is new). A picture it cannot use is still left
  out when the sheet opens, as before. With no template to offer, the sheet counts them among the files it cannot use,
  as for pictures. A template PDF's tiles are templates only: the Photos sheet lists no PDF.
- **Colour** follows a picture template's: a page with colour is kept in colour, drawn behind the ink as such a
  template is, and its preview is gray.
- **Users with no PDF in the folder** see what they saw: the same tiles and jobs, and the sheet's tick asks nothing
  of the folder for a picture.
- **Use as template on a PDF** (`browser.rs`): Files' PDF card has it after Import as notebook, never for a PDF already
  in the templates folder or one of Grimoire's PDF copies, and never in a picker. It is the pictures' copy job and
  limit: a PDF over 16 MB is refused at the request with "Too big (over 16 MB).". The Templates sheet's From a file...
  still picks pictures alone.
- **Strings**: none new ("p. %d" and "Use as template" were there).
- **Tests**: `test_template_pdfs.rs` (the tiles before and after the count, the stored form and its keys, a page used
  as a notebook's template with the PDF gone and in colour, the slices through the queue, the cap at 50 and 51 pages,
  the cap of tiles in all, 16 MB and an empty file with no worker, the worker's refusals, a page that crashes or hangs
  its worker, two such pages, the writer out of memory, a PDF swapped or written over after its first page or right
  after its count, a link swapped in for the cache, no room before the first page and in the middle of a slice, no
  worker, and a sandbox step that fails in the job's own child, a PDF that is never a picture, a removed PDF's pages
  swept, the import watch, a folder of pictures alone and a picture beside a PDF, the queue's order and the jobs
  dropped at exit, and the sheet: its reading of the folder after a lift, a PDF's crossed-out tiles, the page in
  view),
  `bgwork_tplpdf.rs`'s unit tests (the count's strict reading, a long name's page part), `browser.rs`'s
  `a_pdfs_card_in_files_offers_its_copy_into_templates`, and the scenarios `z_tpl_h_pdf_pages`, `z_tpl_i_pdf_refused`,
  `z_tpl_j_pdf_cap` and `z_tpl_k_pdf_use_as`.

## Send a PDF from the Share page (2.2, issue #175)

While the Share screen is open, its page (the index) has a Send a PDF to the Kindle button. The browser sends the
file; once all of it is in, the Kindle asks "Import "2027 Planner.pdf" (12.3 MB)?" over the Share screen with the
send's code under it ("Code 4821", which the page that sent it shows too), and only Import keeps it: the PDF goes
into `grimoire/import`, where the Library's import takes it as any PDF copied in. Share has no password, so anyone on
the same Wi-Fi can load its page while it is open: the question on the Kindle, with the send's code, is the gate, and
everything before it is built so that a PDF nobody said yes to leaves nothing behind.

**The request** (upload.rs; httpd.rs's `route_upload`). `POST /upload` with the PDF's bytes as the body and a
Content-Length, the file's name percent-encoded in `X-Grimoire-Name`, the page's token in `X-Grimoire-Token`. A raw
body, no multipart form: the server reads the request line and the headers as it does for every request, a
Content-Length, and looks at the body's first five bytes; the rest of the body is written, unread. Headers are looked
for in the head alone, never in the body. A
refusal before the Kindle asks is a status of its own with one short line. Once the Kindle asks, the reply opens:
200, no Content-Length (the close ends it), and its first line, `code 4821`, the send's code; its last line, sent
with the answer, says how it ended: `imported`, `declined on the Kindle`, `no answer on the Kindle`, `another PDF was
sent`, `share is closed`, `the Kindle is asleep`, `no room` or `could not keep it`.

**The send's code.** Each upload the server takes has a code of four digits drawn from the system's randomness
(`upload::new_code`, each of the 10,000 as likely). It is given in that send's own reply alone, as its first line,
once the PDF is all in: the page shows "Code 4821" in big type while the Kindle shows the same under its question,
half again the title's size, so the user can see that the question is about the PDF they sent before tapping Import.
**The code is never logged, never written to the storage, never in another connection's answer or in a page, and it
is gone with the send.** Four digits are enough for what it does: it is no password, only a check of one send against
one question; the server draws it, so no sender chooses it, and a question follows another only after the first was
answered or taken away and the quiet time below.

**Who may send.** In this order, each refused with a short plain answer: the Share screen keeps the server (403
`share is closed`: with Share closed and no Live view the server is not running at all); the Host header names the
Kindle by address (`host_ok`, 400); an Origin header, when there is one, is `http://` and the Host header's text, and
Sec-Fetch-Site, when there is one, is `same-origin` (`same_origin`, 403); `X-Grimoire-Token` is the page's token
(401). **Each header these rules read (Host, Origin, Sec-Fetch-Site, the token, Content-Length) is there at most once
and short enough to read: one there twice or too long is refused, never read as absent** (`header_one`). The token is
128 random bits, new each time Share opens (`httpd_acquire`), gone when it closes, in the page alone, compared in
constant time (`same_token`), and never logged or stored. A page of another site the user visits cannot read it (the
share pages send no CORS headers, and `host_ok` refuses a name rebound to the Kindle's address), cannot send the
header without a preflight, which the server refuses (OPTIONS answers 405), and an HTML form cannot send it at all.

**Limits.** One Content-Length of digits only (411 without one, or with any `Transfer-Encoding` line: no chunked
body; 400 with two), at least five bytes (415) and at most `UPLOAD_MAX`, 64 MB (413): the import's limit for one PDF
where the private mapping is refused (`s1::PDF_MAX_READ_WHOLE`), so every PDF sent can be imported on every Kindle;
the page refuses a bigger file before sending. One upload at a time: **a second upload while one is under way ends
both** (the second refused with 409, the first told `another PDF was sent`). **After an upload ends, however it ends,
no new one is taken for `UPLOAD_QUIET_MS`** (5 s, 503: Import, Cancel, no answer, the browser gone, a second upload,
a body refused): longer than the toast that ends a question ("Copied to grimoire/import." or "Not imported."), so a
question that went is seen to go before another can come. A connection sends exactly the length it said: more, with
the head or once the Kindle asks, is refused (400, or the last line `more than its length`) and nothing is kept. Room
for it above the storage's floor, 100 MB left after it (`fsview_room_for`, 507). The body within `UPLOAD_STALL_MS`
(30 s) of each read and `UPLOAD_BODY_MS` (10 minutes) in all (408), read up to 256 KiB a poll; the Kindle asks for
`UPLOAD_ASK_MS` (2 minutes, then `no answer on the Kindle`). The head within a connection's 4096 bytes, and 16
connections, as for every request. A refusal sent while the body may still come is followed by reading and dropping
what still comes for `UPLOAD_DRAIN_MS` (5 s) or until the browser closes, so that the close does not reset the
connection under the answer.

**Before the yes.** Of the body only its first five bytes are looked at before the user's yes: they must be `%PDF-`,
checked before any byte is written and refused at the first byte that differs (415). The body is written to one file
only, `grimoire/.cache/share-upload.part` (`.cache` is a folder Files never lists or enters), made afresh: what is at
its name is removed first (the entry, never what it points at), then O_CREAT|O_EXCL|O_NOFOLLOW, mode 0600, in a
`.cache` reached from Grimoire's folder with O_NOFOLLOW. It is never in `import/` and never under a name the import's
scan takes. **The temporary file is removed whenever its `Part` is dropped without `commit`**: Cancel, Esc, no
answer, a body that stalls or is too slow, a browser that hangs up before the end of its body or while the Kindle
asks (an upload's connection closed for any reason ends it, `client_close`), Share left (`httpd_release`), Live
view's card taking Share's place, sleep (`share_sleep`), a second upload, the server stopping; one a crash left is
removed at the next start (`upload_sweep`, from `share_init`). The file is not synced before the question (a crash
before Import loses it anyway, and a long fsync would hold the UI's loop).

**The name is never a path.** `X-Grimoire-Name`, percent-decoded (a `%` without two hex digits refuses it), is shown
on the Kindle and names the file in `import/`, nothing more, cleaned so that the name shown is what the file is
called (`upload_name`, `cleaned`): what draws as nothing or turns text goes (Unicode's format characters and
Default_Ignorable_Code_Point: direction marks and overrides, zero-width characters, invisible fillers, variation
selectors, tags; `unseen`); a space of another width, or a line or paragraph separator, is a plain space; each
character a name in Grimoire's folders may not have (/ \ : * ? " < > |, a control character) or that draws as no
letter of its own (private use, a noncharacter, a byte that was not UTF-8) is `_`. Spaces and dots go from both ends,
`.pdf` is added where it is missing (any case is kept), and a name past 252 bytes is cut short before its `.pdf`, so
that " 99" still fits. The result keeps `fsview_name_check`'s rules; a name that cleans to nothing, or none, is
`Untitled.pdf`.

**The question.** The Share screen draws the Library's question sheet over itself, as Files draws its Delete
question: `Import "%s" (%s)?` with the name shortened with "..." to fit and the size as the file rows show sizes,
`Code %s` under it in big type, a Primary Import row and Cancel. While it is up, it and Share's X are the screen's
only controls; it answers only a tap that comes down after its frame was shown (`app_ask`, `app_asked_seen`, as the
Delete questions) and lifts on the row it came down on. **Share's X, outside the sheet, is its Cancel and closes
Share**, at once (a refusal waits for nothing, so a question that comes again after every answer cannot keep Share
open), and so is Esc, which closes Share as it does without a question; a turn draws it at its new place and asks
again. Import: `Part::commit` renames the file into `grimoire/import` under the name, or " 2", " 3"... before `.pdf`
where taken, **never over a file** (fsview's `rename_noreplace`, the folder reached with O_NOFOLLOW), says "Copied to
grimoire/import.", ends the browser's reply with `imported`, and asks the Library's scan to look as soon as the
Library is in front (`pdfimport::rescan_soon`); a rename that fails keeps nothing and says why: "Couldn't import PDF.
Is the storage full?" when the storage is full, else "Couldn't import PDF (see grimoire.log)." (the log has the
reason). An Import tap in the moment the question ends without it (the browser gone, its time up) says "Not
imported.". Cancel keeps nothing and ends the reply with `declined on the Kindle`. **A question that ends without an
answer here, for whatever reason (no answer in two minutes, a second PDF sent, the browser gone), is taken away
first, with the toast "Not imported.", and only then can another be drawn** (`ask_sync`): a question is never
replaced in place, even by one that reads the same.

**After the yes** the file is a PDF in `grimoire/import` like one copied over USB: the scan takes it once it holds
still, and the sandboxed worker parses it ("The safe loader and the PDF import", above); nothing in the UI process
parses it.

**The page** (web/upload.js, inline in the index after `window.GRIMOIRE_UPLOAD`: the token, the limit and the words;
served without its comment lines, blank lines and indents, `script_bare`). The script makes the button, so a browser
without JavaScript shows nothing. A pick sends the file as one XMLHttpRequest (no byte of it passes through the
script; a lone half of a UTF-16 pair in its name is sent as `_`), shows "Sending PDF: 42%", then, once the reply's
first line has come, "Confirm on the Kindle." with "Code 4821" in big type under it (never the one without the
other), then the answer, and the code goes: `imported` "Copied to grimoire/import.", `another PDF was sent` or 409
"Another PDF is being sent. Try again.", `no room` or 507 "Couldn't import PDF. Is the storage full?", 413 "PDF too
big: over 64 MB.", 401 and 403 "Open Share on the Kindle, then reload this page.", 503 "Wait 5 seconds, then send
again.", anything else (Cancel, no answer, not a PDF, a connection lost) "Not imported.".

**The log** says what came and how it ended, never the name, the token, the send's code or a header: `httpd: an
upload of N KB is coming in`, `... is in; the Kindle asks`, `httpd: an upload was kept: it waits in import/ for the
import`, `httpd: an upload was refused (<why>)`, `httpd: an upload was not kept (<why>)`, `httpd: an upload was cut
short; nothing kept`, `httpd: the browser that sent an upload left; nothing kept`, and at a start `share: a sent PDF
the last run left unanswered was removed`.

What reaches the share server from the network, and who:

| Surface | Open while | Who can use it | Its limits |
|---|---|---|---|
| Share's pages and downloads (every GET but `/live`) | the Share screen is open | anyone on the network: no password | Host must name the Kindle by address; 16 connections, a 4096-byte request, 30 s idle; renders forked, 2 at a time, others queued 2 minutes at most; a path is decoded once, and that one path decides whether a child renders it, what the log shows and what is answered, in the child too; a route's own words spelled with %-escapes are refused (400), only the names it carries may be; an export is made outside a child only when the fork fails |
| Live view (`/live` and its streams, `POST /live/key`) | Live view is on | a browser paired with the Kindle's one-use code or QR token (pair.c) | sessions in an HttpOnly SameSite=Strict cookie; the key POST is bodyless, its event in a custom header, its preflight refused |
| Send a PDF (`POST /upload`) | the Share screen is open | anyone who loaded the Share page (its token) | one send at a time, 64 MB at most, one Content-Length and each header the rules read once; the body only into one temporary file; the Kindle asks with the send's code, which only the sending page has; nothing kept without Import on the Kindle; 5 s before the next send after one ends |

**The rules, in short.** While Share is open, a browser that loaded its page may send one PDF at a time; with Share
closed nothing is taken. The server takes only what the rules above allow, looks at nothing of a body but its first
five bytes before the user's yes, and writes nothing but the one temporary file until then. Every PDF is asked about
on the Kindle before anything is kept, under the name its file will have, with its size and the send's code, which
only the page that sent it shows. A question that ends without an answer is taken away first, and after any send ends
the next is taken only after `UPLOAD_QUIET_MS`. Only Import keeps a PDF: it goes into `grimoire/import` under a name
that is never a path and never replaces a file, and the sandboxed import parses it as any PDF copied in. Share's X
and Esc close Share at any time, which ends a send and takes no more. A page of another site the user visits cannot
send at all.

- **Strings**: `Import "%s" (%s)?`, Send a PDF to the Kindle, Confirm on the Kindle., Not imported., Another PDF is
  being sent. Try again., Open Share on the Kindle, then reload this page., `Wait %d seconds, then send again.`,
  `Code %s` (Import, Cancel, "Sending PDF: {percent}", "Copied to %s.", "PDF too big: over %d MB." and "Couldn't
  import PDF. Is the storage full?" were there.)
- **Tests**: upload.rs's unit tests (names, tokens, codes, origins, lengths); `test_share_upload.rs`, the server
  spoken to over localhost as a browser on the Wi-Fi would (a PDF asked about and kept with its code in its reply
  alone, " 2", Cancel, every refusal, first bytes split over reads, a refusal read by a browser still sending, names,
  two at once, a body cut short, a browser gone, Share left and the token with it, the server stopping, sleep, a
  crash's leftover and a link at its name, slow bodies, no answer, no room, the quiet time (after an Import too), and
  a log and files without names, tokens or codes); `test_share.rs`'s question (the code drawn under it and in the
  browser's reply, taps before and after it was shown, both answers, X and Esc, a turn, sleep, no answer, leaving, a
  question that ends taken away before the next); tests/upload_ui_check.js (the page's script, its code and the word
  to confirm that comes only with it, from tests/share_check.sh); `test_sec_invariants.rs`
  `a_pdf_sent_from_the_share_page_is_told_as_it_is`; and the scenarios `share_upload_1_imported` (with the quiet time
  after an Import), `share_upload_2_cancelled`, `share_upload_3_refused`, `share_upload_4_twice` (the 5 s),
  `share_upload_5_es_fit_gothic`, `share_upload_5_es_fit_classic` and `share_upload_6_x_closes` (X and Esc while it
  asks). docs/TESTING.md has the Scribe's checks.

## Packages' pictures (2.3, issue #236)

The home redesign's launcher and the Package Store draw pictures that come from outside Grimoire: an installed
app's bundled `.ico` (the home's app row, the All apps page, the package manager's list and detail page) and the
Store's catalog icons and screenshots (its cards, its detail page, Settings > Updates), fetched from the network
into `package-store/assets/`. The main process runs as root and parses none of them: they are decoded by the safe
loader's picture worker, as the pictures of Files are, and what a screen draws is a gray picture read back from a
cache and checked (`pkgpics.rs`, `appicon.rs`, `packagestore.rs`).

- **Nothing in the launcher or the Store decodes a picture.** `packagestore.rs`, `appicon.rs`, `apppkg.rs`,
  `apphost.rs`, `widgetpkgui.rs`, `home.rs` and `library.rs` call no decoder (stb_image through `bgimage.rs`, the
  png crate, the `.ico` reader), and neither does `pkgpics.rs`, whose job hands the file's bytes to the worker.
  The `.ico` reader is `picwork/icofile.rs`, a module private to `picwork.rs`: no other file can call it, and in
  `picwork.rs` the worker's side alone does (`small_one`). `rust/tests/test_sec_invariants.rs` holds both.
- **What a screen asks** (UI thread): it stats the picture's file, never reads it (`PicSrc::of`: a plain file in
  the form's own folder, `packages/apps/` or `package-store/assets/`, within the form's size; a link is not
  followed), reads what the cache holds for it (`picture_cached`), and with nothing there asks for a job
  (`picture_request`). An app's icons are kept in a small table of the UI's so that a draw is one stat a file
  (`appicon.rs` `KEPT`); the Store keeps its own (`pic_waits`). The Library's tick asks and takes in
  (`app_icons_step`, `tick_pictures`); nothing is asked for in a session in which a sandbox step already failed.
  The Store asks for the pictures of what is in front first: while a package's page is up, its icon and its
  screenshot before the list's icons, and the list's jobs still queued leave the queue for them
  (`unqueue_list_pictures`; a running one runs on) and are asked for again as places free up. So a page has its
  pictures after one running job at most, however many cards the catalog has.
- **The job, `BgKind::PackagePictures = 12`**: one picture a job, its path
  `<form>.<size>.<mtime>:<the file's path from Grimoire's folder>` (form `a` an app's icon, `i` a Store icon,
  `s` a screenshot), at most 4 queued or running at a time (`PICTURES_AT_ONCE`; the queue holds 16), dropped at
  exit. While the queue is full none is queued (`bg_queue_full`: a picture is asked for again later, and its job
  never pushes another job out). It ranks with Files' previews (`bgjob.rs` `rank`): never a job the user waits
  on by name. No existing
  kind fits: `FilePreviews` is a file as Files' Covers view listed it, made into a 300 x 400 page. The child
  (`bg_package_picture`) takes only a path its form may have, opens the file from Grimoire's folder one part at a
  time and never through a link (`open_below`), checks it is still the size and time asked for, makes none
  under the storage's free floor, and has ONE run of the picture worker make the picture (`PicPool::for_preview`
  and `small`: never in the writer, no second worker, held to a picture preview's 6 s): an `.ico` alone for an
  app's icon (256 KiB, 256 px a side, the largest entry of at most 64 px, else the smallest: the limits
  `appicon.rs` had), an `.ico` or a picture for a Store icon (256 px a side), a picture for a screenshot (a file of
  at most 8 MiB, kept at most 2,560 px a side: a Scribe page's screenshot is kept as it is).
- **What a job ends with**, by previews' rule for a try: a picture; a "no picture" mark at once when the worker
  refuses the bytes; a try on record (`once`) the first time a worker ends, answers something else or runs out
  of time, and the mark only the second time; or nothing at all when no worker can be had, memory or room is
  short, or the file
  changed or is gone. It ends 0 or 1, or 4 (`pkgpics::CODE_SANDBOX`, a template PDF's number for the same) when
  the sandbox refused its worker a step: the step failed in the job's child, whose session is broken, and
  `bgjob.rs` takes that exit status as it takes a template PDF's and marks the UI's session broken too
  (`bg_poll_job`), dropping the pictures still queued. So nothing more is asked for in that session, by any
  screen, until Grimoire starts again.
- **The cache**, `grimoire/.cache/packages/icons/` and `grimoire/.cache/packages/shots/` (docs/FORMAT.md),
  `<key>.pgm` and `<key>.info`, `<key>` the FNV-1a 64 hash of the file's path, size and time, so a changed file
  has an entry of its own (no trust rides on this cache, unlike a font's verdict, so it is tied to the file's
  identity as previews are, not to a digest). Written by the job alone, atomically, the picture first and then
  the `.info`, never through a link. **The UI takes an entry only as checked plain pixels**: the `.info` by the
  plain-file read with a size limit, parsed strictly and held to the file asked for (its path, size, time and
  form), and the picture by the plain-file read, its header exactly `P5\n<w> <h>\n255\n` for the `.info`'s
  size, which is within the form's side, and its length exactly header and w x h bytes; a cache folder reached
  through a link is not read. Anything else is nothing there, and the entry is made again. Icons and screenshots
  have a folder each because their sizes differ by three orders: past 1,200 files or 24 MiB of icons, or 32
  files or 48 MiB of screenshots, a folder loses its oldest entries, down to three quarters (`prune_plan`),
  after a job that wrote. An app's entry goes when the app is removed or updated (`apppkg.rs`); a Store
  picture's goes with the prune. Deleting the folder loses nothing.
- **What a screen shows meanwhile**, and for good when the worker refuses the picture, no worker can be had or
  the session's sandbox is broken: what it shows for a picture that is missing. The launcher draws the
  manifest's built-in icon name (or the grid); a Store card, the detail page and an Updates row the package
  glyph; the screenshot's frame its glyph, with "Loading screenshot..." only while a screenshot is still to
  come. Nothing falls back to decoding in the main process.
- **How the panel is refreshed**: a picture that came draws the screen in front again and refreshes only the
  rectangle in which the new frame differs from the old (`library::redraw_filling`, `canvas_changed_rect`), as a
  refresh that fills in by itself (`app_invalidate_filling`). Under a press it waits for the lift; behind
  another sheet nothing is drawn, and the sheet's close draws what is under it whole. A picture's download
  that ended asks for that same redraw and no other (`store_tick`): its picture is still to come, so nothing
  is refreshed for it, but for a screenshot frame's words when the download failed. A Store picture that comes
  for a slot the screen in front does not show (a card of another page of the list, the list's cards while a
  package's page is up) is kept in its slot, and nothing is drawn or compared for it (`slot_in_front`); an
  app's icon that comes while the launcher in front does not show it costs one draw and one comparison, and
  refreshes nothing (the launcher's table is filled for every installed app at each draw, so it cannot tell
  which icons the row shows). The Store's status bar
  keeps the clock by the same redraw (`library_tick`): when the minute changes only the clock's place is
  refreshed, and a picture that comes later is compared with a frame whose clock is the panel's, so its refresh
  is its own place. The scenarios that count these refreshes hold the clock still with a `clock` line.
- **Logs** (docs/KINDLE.md): `bg: package pictures of a file (pid N)`, then `package pictures: app-icon|icon|screenshot
  made in T ms`, `... has no picture (refused|slow|ended), marked`, `... gave no picture (slow|ended) ...; one more
  try at another look`, `nothing made (<why>)`, and `the cache of icons|shots pruned: ...`; never a name. And
  `bg: the sandbox refused a package picture's worker a step: ...` when a job's exit status said so.
- **Tests**: `rust/tests/test_picwork_small.rs` (the worker's `T`: an `.ico` with a BMP entry and one with a PNG
  entry, a PNG, a JPEG, one over the side, the refused ones, a worker that ends or hangs, stand-in workers whose
  answers the writer must not take); `test_picwork_fallback.rs` (no pool decodes a small picture in the writer);
  `test_package_pictures.rs` (the job: every form made, refused files marked, a try and then the mark, a changed
  file, a file through a link or outside its folder never read, a cache entry that does not read or is another
  form's, the prune and the job's own call of it, never through a link, four jobs at a time, the pictures queued
  at exit dropped, no worker writing nothing, and a sandbox step refused in a job's own child breaking the
  session of the process that asked); `test_app_icons.rs` (the launcher: the built-in icon at once
  and no worker started by a draw, the picture after the tick's job, an app's entry gone with the app);
  `test_sec_invariants.rs` (no decoder named in the launcher's and the Store's files; these sentences against
  the code); `picwork/icofile.rs` (a PNG entry's pixels against the png crate's, which the tests alone build),
  `pkgpics.rs` (a full queue), `packagestore.rs` (the asking order, a slot not on the screen), `apppkg.rs` and
  `canvas.rs` unit tests; the scenarios `z_apps`, `z_apps_icon`,
  `z_package_store`, `z_package_store_pictures` (the Store's clock too), `z_package_store_refused`,
  `z_package_store_first_visit` (a network stood in for: the refreshes of a first visit),
  `z_package_store_page_first`, `z_pictures_under_a_press`, `z_pictures_no_worker` and
  `u_update_4_packages`. Under the sandbox's real steps `T` and the job have a case in `test_sandbox_linux.rs`
  (`small_pictures_are_made_in_the_real_sandbox`), which only CI's Linux job runs; docs/TESTING.md has the
  Scribe's check.

## The package kit (2.3, issue #267)

Widgets and apps are WebAssembly modules of installed packages, run by the wasmi interpreter inside Grimoire's own
process: `widgetwasm.rs` hosts a widget's frame over the notebook, `apphost.rs` a full-screen app, and
`wasmhost.rs` holds the rules of a call they share (a store's limits, how a call past a limit ends, how a module's
memory is read and written, how numbers are held near the body, how the host's work is charged to the call's
instruction budget). Each host has its own import module, `grimoire`, whose calls differ between the two.

Both link a second import module, `grimoire_kit` (`kithost.rs`; [KIT.md](KIT.md) is its reference), whose calls
are written once and mean the same in either: the theme's standard sizes, text by role, and the elements Grimoire's
own screens draw, which take the theme's standard size when a call gives them none. The sizes are functions of
`globalui.rs` and `ui.rs` that the screens they come from read (Settings' rows, the Package Store's action buttons
and chips, the home's chips and Sort; a field's height, which no screen draws yet, is the kit's own), so a
package's row given no height is Settings' row pixel for pixel. A host gives the kit
its body, its limits and its records through the `KitHost` trait; a kit command is one of the host's drawing
commands, drawn in the order the module called it. The work of each call is a function that no host's type is part
of, so one copy of it serves both hosts, and each host's linker holds a thin call of it.

Every call of the kit keeps the rules of the host it runs in: the fixed charge first; a length compared with its
limit before the module's memory is read; the host's work paid from the call's budget, by the app host's charges in
both hosts; drawing held to the body (`on_screen`, the body's clip); a command and a hit region counted against
the host's limits; and, in a widget, drawing only for a package that declares `editor:overlay`. A package's text
is drawn with no report to the translation fit check, and its icons at most 1,024 px each way. A module that
imports a call of the kit this Grimoire does not have is not started, and its frame or a toast names the call when
the name has a call's shape. The text a widget's frame shows in place of its body is at most 256 bytes.

Input (issue #272): a module may export `kit_event(kind, id, a, b, c) -> i32`, which both hosts call for what
happens in the body. One recogniser, `KitPointer`, makes a contact a TAP, a PRESS at `HOLD_MS` or a drag (its
samples gathered, the newest 256, for DRAG_MOVE and `event_points`), and a palm or a gesture cancels it; an app's
keys and a change of a package's settings are events too. Input calls the module at once (and the hosts' own
`app_pointer`, `app_key` and `widget_tap` as before); the drawing pass it owes (`KitInput`) is drawn by the host's
tick once for all the input since the last: none while a contact may still be a tap, one every 120 ms while it is
down, and only the part of the screen the pass changed (`kit_keep`, `canvas_changed_rect`) is refreshed, what fast
refreshes covered while it was down cleaned once after the lift. While an app is
open the keys are its own, before the shortcuts; only `back` and `home` act, and leave it (`app.rs`,
`APP_LEAVE_ACTIONS`). On the Kindle keys are read only while Settings > Shortcuts is on.

## Corner & edge gestures (fork: Edge gestures, design in docs/superpowers/specs/2026-12-24-corner-edge-gestures-design.md)

Sixteen one-finger gestures on an open page, each bound to any action a touch can do on a page, or to nothing: a tap and
a hold (450 ms, still) in each corner, and a swipe along each edge each way. They are the fork's own system beside
upstream's Gestures (`touchgest.rs`, `gestures.ini`), in `edgegest.rs` (the ini codec, the pure recognizer, the page and
status-bar glue) and `editor/edge.rs` (the page-is-free test), kept in `<root>/edge-gestures.ini` (FORMAT.md; unknown
lines carried, an unreadable file means no gestures and no writes until Reset).

**Zones and gating.** A corner is a 12 mm square, an edge strip 8 mm deep between the corners; a swipe may start in a
strip or in either of its corner squares, goes 25 mm along the edge, strays at most 14 mm from it and goes twice as far
along it as across. The top corners and side strips start under the status strip; the top-edge swipes happen on the
strip itself, where a sideways move did nothing before. Only a touch that would become "a finger on the page" is
considered (the panel, widgets, a selection, any sheet, menu or keyboard keep theirs), only with upstream's Gestures
switch on, the page idle, and the pen not near (the palm rules). A gesture with no action is not recognized at all, so
with nothing assigned the feature is inert. A corner gives way to what is drawn under the finger: a corner's tap on a
badge (Ask's, a coach's, Zotero's), an Ask prompt box's tag or border, or a link opens that as the page's own tap
would, and a corner's hold on one of the user's links that has a card (links writable) leaves it the card; the unmarked
top of an answer or feedback page (whose tap goes back) does not count, so the top corners still work there.
When one fires, the page's own handling of that contact is cancelled and
the action runs as a two-finger gesture's does (`editor_shortcut_at`, `ActionSrc::Touch`), with a 1.2 s toast naming it
when it changed something and raised no toast of its own.

**Hooks in upstream files.** Every Rust line below carries `// fork: Edge gestures` (`# fork: Edge gestures` in a `.qs`),
so they can be found with `grep -rn "fork: Edge gestures" rust tests`. After an upstream merge each must still be
there, and its neighbours may have moved. Whole new files (`edgegest.rs`, `edgegest_sheet.rs`, `editor/edge.rs`,
`rust/tests/test_edgegest.rs`, `tests/scenarios/zz_edge_*.qs`, `tests/fixtures/edge-gestures*`) need nothing.
- `lib.rs`: `pub mod edgegest;`, `pub mod edgegest_sheet;` and the `pub use crate::edgegest::*;` in the prelude.
- `editor.rs`: `pub(crate) mod edge;` (near the top); the Edge-gestures case of `editor_shortcut_in`
  (`SHORTCUT_EDGE_GESTURES` opens the screen); the finger's down on the page (`edge_page_down`, in the not-quiet branch
  of the pointer-down); `owner_pointer`'s first line (`edge_page_pointer`: the page's moves and lift); `editor_tick`'s
  line after the Library/Settings early return (`edge_page_tick`).
- `app.rs`: the two fields on `App` (`edge`, `edge_sheet`); the load in app start; `es_free` in the free path;
  `es_key` before the key shortcuts; `edge_top_event` before quick settings and `es_event` after Link to Napture's sheets,
  both in `app_event_screens`; `app_overlay_rect` (one added `let toast = ...es_rect` line above the unchanged `rect_union` line);
  `es_sleep` in `app_sleep`; the cover and uncover in `app_flush` (the comment line, `edge_covered`, the `Ui` mode line,
  and `es_uncover`; the union with `self_dirty` also lets `quick_cover` repaint over a hiding toast, which is
  intended); the `edge.` and `edgesheet.` probe prefixes.
- `editor/ask.rs` and `editor/feedback.rs` (fork files, Ask's and Coach's): `ask_follow` and `feedback_follow` are
  wrappers of `ask_follow_in` / `feedback_follow_in`, whose `back` flag (false for a corner's tap) leaves out the top of
  an answer or feedback page; the flag is the first test in each `back_to` closure.
- `quick.rs`: the `quick_tracking` accessor (one line; the edge code asks whether quick settings has a contact).
- `library.rs`: `H_EDGE_GESTURES` (421); `app_edge_load` where Settings reloads the gesture files; the one row pushed on
  the Gestures sheet; its tap handler arm; the `gestures.edge` probe name arm; `library_shortcut`'s Edge-gestures case;
  the `edgesheet.` prefix in the tap-target resolver; and the test counts of the System group (7 rows, 5 on Buttons,
  and the (7, 5) and (4, 3) pairs).
- `actions.rs`: `SHORTCUT_EDGE_GESTURES` (204) and its comment; `K_SYSTEM`'s length and row; `K_ACTIONS` (length and the
  `edge-gestures` name); `ACTIONS` (length and the entry); the `PL_ALL` places row; the places assertion in its test.
- `tests/scenarios/z_services_4_actions.qs`: the Gestures and Buttons System list's end moved down one row (two
  commented blocks); `v_gestures_shape_clear_reset.qs`: Reset gestures' tap point, one row lower (a comment line).
- `docs/FORMAT.md` (no marker, markdown): the `edge-gestures.ini` line of the root's file list.
Probes: `edge.*` (`edge_probe`) and `edgesheet.*` (`es_probe`, with the `tap library edgesheet.NAME` targets of
`es_point`); scenarios `zz_edge_*`.

**The screen** (`edgegest_sheet.rs`, action `edge-gestures`, id 204, System group, offered everywhere; also a row on the
Gestures sheet) is an app-level overlay in the pattern of `linkui.rs`, so it opens over the Library, Settings and a page
alike: its contacts and keys come first while it is up, `app_flush` overlays it for the present and puts the screen's
pixels back after. Its list view is a card with a small picture of the page (a spot for each slot: a dot for a tap, a
ringed dot for a hold, an arrow for a swipe, filled when the slot has an action), the sixteen rows (the slot, what it
does now), Reset and Done; the rows are one column when each keeps an 8 mm target, else two (taps and holds, then
swipes), and the picture is the left column. A row or a spot opens the picker: Nothing and the nine groups, then a
group's actions that pass `action_sources & SRC_TOUCH`, `action_places & PL_PAGE` and `action_offered` (each member of a
pair its own row), paged by arrows when it is long, never scrolled. A pick is saved by copy: the map is cloned, the slot
set, the clone written atomically, and only then is it the live map (a refused write toasts and keeps the old map).
Reset asks first when a slot is set, and is also the way out of an unreadable file. Esc or Back steps back (picker,
list, close). Refreshes are Ui (GL16) of the card, over the old and new card when the view changes; never Full, no
animation. Contacts that came down before the new view reached the panel (`app_asked_seen`) answer nothing.

## Ask sheet query list (fork: Ask, design in docs/superpowers/specs/2026-12-11-ask-sheet-query-list-and-auto-digest-switch-design.md)

A tap on the Ask sheet's Query row opens a card listing every query (built-in presets, then the reader's own), the
current one checked and every row's text aligned after the icon slot. Picking a row sets the query as cycling used to
(resetting the other rows to its defaults) and returns to the main card; a long list shows `QUERIES_PER_PAGE` (9) at a
time with a More row that pages on and wraps. The `query` set-key still cycles. Probes: `editor.ask.view` = `queries`,
`editor.ask.queries.page`; controls `queries.N` (preset index) and `queries.more`. Scenario: tests/scenarios/zz_ask_queries.qs.

## Book digest (fork: Ask Gemini, design in docs/superpowers/specs/2026-12-04-grimoire-book-digest-design.md)

A notebook with at least `digest_min_pages` document pages (pages with an imported-PDF paper; 60 by default) is a
book. Gemini reads it a chapter at a time and keeps a short digest of each chapter (title, summary, key terms, the
chapter's argument), which Ask's "Nearby pages + book digest" level, "Where was I?" and "Chapter outline" use. The
code is `digest.rs` (the files), `digest_plan.rs` (chapters, pure), `digest_job.rs` (the background job, the page-turn
hook) and the Book rows of `ai_sheet.rs`; the editor's side is in `editor/ask.rs`.

- **Chapters** come from, in this order: three or more links on a contents page, the reader's own page names (names
  the PDF import wrote are ignored), the PDF's outline, an accepted "Find chapters with Gemini" proposal, else chunks of
  `digest_chunk` pages. Chapters are ranges of PDF pages: the k-th document page is page k, whatever else sits between.
- **Files**, under the Ask folder `<ai_dir>` (`ai/` in the data root): `digests/<key>.ini` holds the digest, one
  `[first-last]` section a chapter, one file per PDF and shared by every notebook on it (`<key>` is the PDF's SHA-256,
  else `nb-<id>`); `digests/plans/<nb>.ini` is the chapter plan the UI reads without hashing anything (`key`, `book`,
  `doc_pages`, `chapter = first-last built title`); `reading/<nb>.ini` is the reading position (`last_read`, `page_id`),
  written when a book is opened, at most every `POS_EVERY_S` seconds of page turns while it is open and when it is left. Jobs leave
  `jobs/<nb>.digest.req` (kind, `upto`, `at`, `auto`; a file without `auto` is not automatic) and `.digest.result`.
- **Triggers:** reading past a chapter builds the digest of the chapters before it in the background (`digest_auto`);
  opening a book that was last read `recap_after_days` or more ago queues "Where was I?" (`auto`: it says nothing if it
  fails or the month's cap is spent); the Ask sheet's Book rows ask for a recap, an outline, the whole digest or a smart
  split by hand. Every call is added to `usage.tsv` and counts against `monthly_cap`.
- **Pages it inserts:** a recap before the page it was asked from, an outline before the first page, a proposed-chapters
  page before the page asked from. They are typeset like Ask's answers (template paper, named in the Index: "Where was
  I? \u00b7 date", "Book outline", "Proposed chapters") and tagged in the `[digest]` section of `answers/<nb>.ini`
  (`<page id> = recap|outline|split`), so they are never chapter edges, never Ask targets and never counted as
  document pages. Making an outline or proposal again replaces the old one unless it has ink; recaps add up.
- **Settings** (`<ai_dir>/settings.ini`): `digest_model` (`gemini-3.1-flash-lite`), `digest_auto` (`on`),
  `digest_min_pages` (60), `digest_chunk` (20, 1 to 200), `recap_after_days` (3, 0 turns the automatic recap off).
- **Auto digest switch:** the Ask sheet's Book section has an Auto digest On/Off row (spec:
  docs/superpowers/specs/2026-12-11-ask-sheet-query-list-and-auto-digest-switch-design.md). Off writes `auto = off` as a
  top key of the PDF's digest file (created with just the header and `key` if there is none), so it holds for every
  notebook on that PDF and an older binary keeps it. It stops only the automatic work: the page-turn builds, a running
  automatic build before its next chapter, and the automatic recap; Build digest, Where was I?, Chapter outline, Find
  chapters and the "Nearby pages + book digest" context still work and built entries stay. The sheet reads the switch on
  the UI thread from the notebook's plan file (`digest_auto_off`, top 4 KiB only); with no plan file yet it reads as on
  (the free plan-only run still happens), and tapping it then toasts "Try again in a moment: the book is still being prepared".
- **Probes** for scripts (tests/scenarios/zz_digest.qs): `editor.ask.book` (shown|hidden), `editor.ask.rows.build`, `editor.ask.rows.auto`, `editor.ask.book.auto` (on|off|all-off),
  `editor.ask.digest.pages|recap|outline|split` (counts of tagged pages), `editor.ask.page.name`.

## Ink + audio sessions (fork: Sessions, design in docs/superpowers/specs/2026-12-25-ink-audio-sessions-design.md)

The Kindle Scribe has no microphone, and `.qpg` page files keep relative stroke timestamps only (with erased and
moved strokes discarded). Ink + audio sessions let the owner explain a concept out loud on a notebook page while
recording voice on a phone, attach that recording afterwards over the Share page, and later re-live the explanation
on the Kindle over Bluetooth earbuds: watching the ink rebuild (erasing, lasso moves, shape snaps, undo/redo, and
page turns included) in step with their voice, tapping any piece of ink to hear what was being said when it was
drawn, and nudging the sync in ±0.5 s steps. Sessions and replay never modify `.qpg` page files: a missing or
damaged session leaves the notebook untouched.

**User flow.** Panel ▸ `Session` (`SHORTCUT_SESSION`, id 205, Tools group, `IconKind::Clock`) starts or stops a
session on the open notebook (at most one session runs at a time across notebooks). While running, a small top-left
`● Session N min` pill paints in the status area (updated once a minute with `RefreshMode::Ui`, no flash). The
session stops when the owner triggers `Session` again, closes the notebook, reaches 2 h, or hits the 64 MiB log cap.
Afterwards, with the Share screen open, the phone's Share page offers "Send a recording to the Kindle"
(`web/upload_audio.js` → `POST /upload-audio`); the Kindle shows a 4-digit code and asks which finished session to
attach it to (`Attach`, `Other session` when multiple sessions exist, or `Cancel`; re-attaching notes that it will
replace the existing recording). On every page touched by a session with attached audio, a 9 mm speaker badge sits in
the top band (to the right of any Coach feedback badge, backed by an in-memory per-notebook cache invalidated by
`session_cache_gen()` so paint paths never scan the disk). Tapping the badge opens the bottom player bar
(`session_bar.rs`): `◀10`, `Play`/`Pause`, `10▶`, seek track, `MM:SS / MM:SS` clock (plus `approximate` when needed),
`Replay ink`, `Nudge -`/`+` (±500 ms, persisted immediately to `<sid>.ini`), and `×`. While the bar is open, a finger
tap on ink (3 mm radius, never editing ink; pen still writes when replay is off) seeks audio to `audio_pos − 3 s`
(`SEEK_LEAD_MS`) using the logged strokes of that page.

**Modules and hooks in upstream files.** Every fork hook carries `// fork: Sessions` (`grep -rn "fork: Sessions" rust web`).
New fork files are `session_log.rs` (binary framing, `StrokeKey`, multiset `page_diff`), `session.rs` (active session
state, buffered disk appends, `.ini` persistence, clocks), `session_align.rs` (pure line-up maths), `audio_stream.rs`
(streaming symphonia `isomp4`/`aac`/`mp3` decoder with seek and duration `probe`, using a pinned per-crate MPL-2.0
exception in `rust/deny.toml`, feeding `audio.rs`'s single `mixersink` stream and `AudioEvent::Position` every
250 ms), `session_replay.rs` (pure timeline rebuild, `steps_between`, `ink_time_at`), `session_attach.rs` (magic
check, probing, candidate ranking, atomic commit), `session_bar.rs` (pure bar layout/draw/pointer), `session_ui.rs`
(pill, badge cache, player bar state, tap-to-seek, replay overlay), and `web/upload_audio.js`. Thin hooks in upstream
files:
- `lib.rs` (module declarations), `assets.rs` (`WEB_UPLOAD_AUDIO_JS`), `actions.rs` (`SHORTCUT_SESSION = 205`),
  `anki_audio.rs` (ignore `AudioEvent::Position`).
- `editor.rs`: `Owner::Session`; `mark_changed` → `session_note_open_page` (covers drawing, erasing, lasso, shape
  snaps, undo/redo, and external changes such as Zotero ink erase); `go_to_page` → `session_note_open_view`;
  `close_notebook` → `session_stop_if` + `session_ui::on_close`; `editor_open_notebook` → `session_ui::on_open`;
  `editor_tick` → `session_tick` + `session_ui::tick`; `draw_menus`, `link_follow`, `editor_event_in`,
  `owner_pointer`, `editor_shortcut_in`, `editor_panel_point`, `editor_probe`. `editor/feedback.rs` adds
  `feedback_top_right` so the speaker badge clears Coach badges.
- `upload.rs` (`Part::create_audio`, `audio_part_path`, `upload_sweep` cleanup), `httpd.rs` (`POST /upload-audio`
  and `httpd_upload_audio_*`), `share.rs` (audio attach confirmation card and `Other session` cycling).

Logging never writes to disk on the pen path: `mark_changed` diffs `page.strokes` in memory (with a matching-prefix
fast path) into an in-memory buffer, and `session_tick()` flushes appends every 2 s (`FLUSH_INTERVAL_MS`) or 256 KiB
(`FLUSH_BYTES_THRESHOLD`).

**The line-up rule (`session_align.rs`).** On upload, `web/upload_audio.js` sends `X-Grimoire-Phone-Now`
(`Date.now()`), `X-Grimoire-Last-Modified` (`file.lastModified`), and `X-Grimoire-Phone-Tz`
(`Date.getTimezoneOffset()`), and the Kindle samples its own `CLOCK_BOOTTIME`, `CLOCK_REALTIME`, and kernel
`boot_id`. On Android (verified 2026-12-25 on the owner's Samsung Voice Recorder), `lastModified` reflects the save
step and varies by 0.7–3.0 s after Stop, whereas the default filename (`Voice YYMMDD_HHMMSS.m4a`) encodes start time
in the phone's local timezone with a consistent 1.2 s lag. Therefore:
- If the filename contains `YYMMDD_HHMMSS` or `YYYYMMDD_HHMMSS` (not inside a longer digit run), `phone_start` is
  that local timestamp converted to UTC via `X-Grimoire-Phone-Tz` plus `NAME_LAG_MS` (`1200` ms). Otherwise (a
  renamed file), `phone_start` falls back to `lastModified − duration_ms` and sets `approx = true`.
- Subtracting on the phone's own clock (`ago = phone_now_ms − phone_start`) cancels any constant skew between phone
  and Kindle clocks.
- When `boot_id` matches the session's `boot_id` (no Kindle reboot since the session), `ago` is mapped onto
  `CLOCK_BOOTTIME` (`rec_start = kindle_boot_ms − ago`), making alignment immune to Kindle sleep and NTP wall-clock
  jumps. If the Kindle rebooted between the session and the upload, alignment falls back to `CLOCK_REALTIME` and
  marks `approx = true` so the owner sees the indicator on the player bar and can nudge.
- Overlap is plausible when `overlap_ms > 0` and `overlap_ms >= min(30_000, min(rec_dur, sess_dur) / 2)`. The
  candidate with the largest plausible overlap is offered first (`ambiguous = true` if the runner-up reaches ≥ 80% of
  the best). If no session is plausible, the recording is still offered against recent sessions with `offset_ms = 0`
  and `approx = true` (lined up to session start, still nudgeable).

**Share upload and deliberate gate relaxation (`httpd.rs`, `session_attach.rs`, `share.rs`).** `POST /upload-audio`
reuses the Share upload defenses of "Send a PDF from the Share page": Share open, `Host`/same-origin check,
`X-Grimoire-Token`, explicit `Content-Length` (no chunked encoding), single active upload slot, quiet period,
100 MiB free-space floor (`fsview_room_for`), 4-digit code shown on both sides, and leading magic-byte validation
(`AUDIO_MAGIC_LEN = 12`: m4a `ftyp` at bytes 4..8, or mp3 `ID3` / frame sync) before writing to
`.cache/share-audio.part`. (The browser file input intentionally omits `accept` because Android's `audio/*` opens
the photo/video picker only.) **Deliberate gate relaxation:** unlike Send a PDF (which inspects only the first five
bytes `%PDF-` before asking the owner), attaching a recording requires its duration to compute overlap, pick the
matching session, and display the right question on the Kindle. Once the upload body finishes arriving in
`.cache/share-audio.part`, the Kindle therefore parses the container header (`audio_stream::probe`, bounded by
`AUDIO_UPLOAD_MAX`, verifying a supported audio decoder exists) before showing the confirmation sheet. Still,
nothing is kept or written into any notebook without the owner tapping `Attach` on the Kindle; a declined, timed-out,
superseded, or failed upload unlinks `.cache/share-audio.part` immediately (`Part::drop`, plus `upload_sweep()` on
startup) and leaves nothing behind.

**Replay rules (`session_replay.rs`, `session_ui.rs`).** Replay draws onto its own off-screen `Canvas`
(`ReplayOverlay`) blitted over the page area; it never alters the live `Page` or `.qpg` file, ignores pen input
while active, and restores the live page canvas on exit. During ordinary forward playback on the same page with no
removals or erase strokes, ticks batch at `REPLAY_BATCH_MS` (`250` ms, matching `audio::POSITION_STEP_MS`, ≤ 300 ms)
and use `steps_between` + `stroke_at` to draw only the newly added strokes onto the overlay canvas, invalidating
their combined bounding box with `RefreshMode::Fast` so e-ink never flashes per stroke. A full `page_at` +
`page_render` rebuild with `RefreshMode::Ui` runs only on replay start, seek or backward jump (`new_t < ov.log_t`),
any stroke removal (`step.removed`) or erase stroke added, or a page change (`view_at(replay, new_t) != ov.page_id`).

**Limits.**
- Session duration: **2 h** (`SESSION_MAX_MS = 7_200_000` ms) — auto-stops.
- Session log size: **64 MiB** (`SESSION_LOG_MAX_BYTES`) — refuses further records and auto-stops.
- Audio file size: **128 MiB** (`AUDIO_UPLOAD_MAX` / `MAX_STREAM_BYTES = 134_217_728` bytes), checked before
  accepting an upload or opening a stream; streaming decode bounds memory to chunk buffers (`CHUNK_FRAMES = 1764`).
- Audio upload body time limit: **20 min** (`AUDIO_BODY_MS = 1_200_000` ms), with the same 100 MiB free-space floor.

**Probes and scenario.** Editor probes `editor.session.{active,badge,bar,playing,pos_ms,replay,replay.page,replay.t}`;
panel tap targets `session.{badge,back10,play,fwd10,replay,nudge_minus,nudge_plus,close,track}`; Share targets
`ask.attach` and `ask.other`. Scenario: `tests/scenarios/zz_session_1.qs`.

## Link to Napture (grimoire-link/2)

A computer running Napture pairs with the Kindle once and then reads its notebooks with no screen open on the
Kindle. docs/LINK-PROTOCOL.md is the contract both sides follow, and docs/link-protocol/vectors.json holds its test
values; the Kindle's code is split by what each part may touch:

- `linkwire.rs`: the primitives and message forms (X25519, HKDF, AES-256-GCM records, names, the datagrams), with no
  state. `test_link_vectors` runs every value of vectors.json through it.
- `linkstate.rs`: the link's whole state (the pairing card, the paired computers and their file's text, the
  sessions), pure: it reads no clock, file or log; each call is given the time.
- `link.rs`: the facade the app and the server call (section 14 of the protocol), one state behind one lock
  (`LINK`), with the questions, the decline throttle, Live view's part and the migration.
- `linkhttp.rs`: the `/link/v2/` routes through the gate (a child module of httpd.rs, answering with the server's
  helpers). `linkfind.rs`: discovery on UDP 47823.

### The server, its lifetime and discovery

The link is the share server's third owner (`HTTPD_LINK`, beside Share and Live view): while Settings > Link to
Napture is on and the Kindle is awake, `link_tick` keeps the server up on any screen, and releases it as the link
goes off or the Kindle sleeps. While the link alone keeps the server (no Share screen, no Live view), only /link/
routes are answered; every other route answers 404 until its owner opens.

Every request whose path starts with /link/ goes through the gate of the protocol's section 8.1, in its order, before
anything else reads it (`linkhttp::link_request`), and the first rule that fails answers. A request in the 2.4 form
(anything under /link/ that is not /link/v<N>/) is answered 403 with a fixed English text and its body unread
(`OLD_COMPUTER_TEXT`), so a 2.4 computer leads its user to update and pair again. The link's reply bodies are
protocol, in English whatever the Kindle's language, never put through `tr()`. A request's head, and a short
request's body, are whole 5 s after its accept while the link keeps the server (`LINK_HEAD_MS`); the body is read
before the request is answered (`linkhttp::link_wants`). httpd logs a /link request by its route alone
(`linkhttp::logged_route`), never its body or a name.

What httpd holds for a session (an events answer held, a render queued or running, a PDF body coming in, the Live
view token) is tagged with that session, and httpd asks `link::session_alive` for each on every poll: what an ended
session held is closed or stopped (`link_sessions_check`). An events request is held 25 s at most, one for each
session (`EVENTS_MS`): a newer one answers the older at once. A paired computer's covers, pages and folder faces are
renders as Share's are: queued for the render children with their caps, two at once for each session
(`LINK_RENDERS_RUNNING`) and 8 waiting at most (`RENDERS_QUEUED`), the next answered `busy`, so one computer holds
neither every connection nor every child. The render job and its sealer leave the connection's slot in the child
before its caps (`serve_in_child`), and the parent drops its copy as the child takes the connection; none renders in
the UI process, not even when the fork fails (it is answered `busy`, sealed: `linkhttp::link_render_refused`). The
listing is made again only when the Library's generation has moved on or the notebooks folder, folders.ini or
folder-looks.ini changed, and then reads only the notebooks whose notebook.ini changed (`linkhttp::manifest_with`): a
change costs the UI process one notebook, not the whole Library.

A connection's head must be whole 10 s after its first byte and 30 s after its accept (`HEAD_DEADLINE_MS`,
`HEAD_TOTAL_MS`), however steadily it comes. One address keeps at most 4 connections that have been reading a head
for more than a second (`PER_ADDR_SLOW`), or that read and drop what follows an early answer: a new one closes its
oldest. A connection drops what follows its answer (Draining) only while its body is not all in. A full table makes
room by closing a connection that said nothing for 3 s, else the oldest draining one, else the oldest slow head.

Discovery has no thread of its own: `httpd_poll` reads its UDP socket (port 47823) on the main loop, non-blocking,
at most 16 datagrams a pass (rust/PORTING.md section 6). The socket is open while the link is on and the Kindle
awake (`link::udp_wanted`); a port another program holds is tried again every 5 s. Discovery broadcasts only while
the pairing card is open (`linkfind::pairing_window`, which link.rs alone calls): the card's announcement (the
Kindle's name and server port) as the card opens and every 2 s while it stays open, and nothing at all otherwise.
At most 32 datagrams a second reach any check, 4 a second from one address (`CHECKS_PER_S`, `CHECKS_PER_ADDR_S`);
the rest are dropped unread. A card probe (exactly 256 bytes, so no answer is larger than its probe) is answered
with the announcement while the card is open, 4 answers a second in all and 1 a second for each address. A find
probe from a paired computer whose Kindle's address changed is answered only once its tag checks, 4 answers a
second, each to the address the probe came from only. The 2.4 probe is ignored and no 2.4 datagram is sent. The
launcher opens UDP 47823 on wlan0 beside the server's TCP port, and closes both as Grimoire exits.

### Pairing, the keys and the sessions

Pairing starts on the Kindle: the pairing routes are taken only while the pairing card is open, and the card accepts
one attempt (`linkstate::LinkState::card_open`). The two sides compare a six-digit number made from both sides'
keys: the card shows it beside the computer's name once the computer revealed its part, says to confirm only if the
computer shows the same number, and its Confirm takes input about 1 s after the number appears
(`PairCard::confirm_ready`). The number is drawn on the card and nowhere else: never in a toast, the log or Live
view (`PairNumber`'s Debug shows no digit). Each side stores the pairing only after the other side's Confirm checks.

The paired computers and their keys live in Grimoire's own folder, `<state>/<root tag>/link/peers`
(`userfonts::own_state_folder`): 0600 in 0700 folders, written whole to a `.tmp` and renamed, never in the data root
the computer sees over USB. A build with no folder of its own has no link: the Settings rows are hidden
(`link::link_available`). The first start of this version overwrites the 2.4 link's key files with zeros and removes
them (`link.rs`'s `drop_old`), with the folder that builds before 2.4 kept on USB storage; pairings made with 2.4 are
not carried over, and the Link to Napture row says once that computers pair again (`link::old_pairings_dropped`).

No forked child keeps a key: `child_caps_apply` first zeroes every key, half-open session, card secret and sealer in
every child that runs on without an exec (`link::wipe_in_child`, which also clears httpd's and linkhttp's copies), and
the process that holds them makes no core file (`RLIMIT_CORE` 0, as the sandbox's workers have it). A child that
finds the link's lock held by another thread as it forked leaves at once. Bluetooth's request child, which makes one
HTTP request and never execs, calls `link::wipe_in_child` itself; every other fork's child execs at once.
test_sec_invariants lists every fork in rust/src with what its child does, and fails on a fork it does not list.

A paired computer's requests run in sessions (the protocol's section 7): every request and answer after the start is
a sealed record under the session's keys, its counter taken once, in order within a window. A session ends after 10
minutes without a request, 4 hours, its byte budget or its counter's end, and when the row goes off, the Kindle
sleeps, or its computer is forgotten. Forget and Forget all end everything that computer started: its sessions, a
question it brought, a PDF it is sending, its renders and its Live view.

### The questions and Live view

A paired computer's PDF is offered first: the Kindle asks its user (Import or Decline, 120 s at most), and the body
comes only after Import, within 30 s, into Share's temporary file and then import/. After 3 declines of one
computer's PDFs within 10 minutes, that computer's offers answer busy for 10 minutes (`DECLINES_MAX`,
`DECLINE_WINDOW_MS`, `DECLINE_BUSY_MS`). While an accepted body comes in the Kindle counts it as use
(`httpd_link_receiving`); a PDF that waits for its answer feeds no idle timer.

The Kindle asks its user each time a computer starts watching Live view through the link (`link::live_question`,
`link::live_answer`): the question comes up at the next lift of the pen or finger, its buttons take input about 1 s
after it appears, and it goes 30 s after it appeared unanswered (`LIVE_QUESTION_MS`). After 3 Don't allows to one
computer within 10 minutes, its starts answer busy for 10 minutes without asking (`DECLINES_MAX`, as for PDFs, counted
apart), so that a computer asking again after every no cannot keep the question over the screen, Paired computers
included. The log says when its frame reached the panel (`link: the watch question is shown`), never who asks, so that
a slow start can be read from it. A yes is spent when the token is issued. The token is the link's own
(`link_live_open`): one at a time, good from the address that asked for it and from no other (`session_scopes`), first
used within 30 s (`LINK_LIVE_FIRST_MS`), for watching only (`/live/keys` lists no keys for it and `POST /live/key`
answers 403), and it takes none of Share's sessions. Allowing another computer ends the first one's Live view. Its
viewers stop with its session (`live::live_end_link_viewers`), and Live view stops 8 s after the link's last viewer
left, unless Share's own viewers watch; Share's screen opening Live view makes it Share's (`link::live_shared`), from
its Live view button or by Share opening while Live view runs (`share_open_live`). Live view's frames travel as for
Share, unencrypted on the local network.

While a computer watches through the link, Live view's chip shows it as for a browser watching through Share
(`live_chip`: beside a notebook's panel or in the top right corner, and none while a menu, a sheet, Settings or the
Pages view covers a notebook); the link draws nothing of its own. Stop on Share's Live view card ends the link's watch
at once (`link::live_stop_on_kindle`, `httpd_link_live_end`): the token and the link's viewers go, the link does not
start Live view again, and a yes not yet spent goes too; that computer's next start answers declined, once, and the
one after asks again. A link viewer keeps the Kindle awake at most 10 minutes without local input
(`link::LIVE_AWAKE_MS`); then the Kindle sleeps as usual, which ends the watching.

### The Kindle's side: Settings, the pairing card and the questions

Settings > General has Link to Napture (on or off; off by default) and two rows under it, Pair a computer and Paired
computers (settingsmenu.rs). The three rows show only where the platform keeps Grimoire's network up for a paired
computer (`Services.link`, light.rs) and the link can keep its keys.

The card, the list and the link's two questions are the app's, not a screen's (linkui.rs), as the quick settings panel
is: their contacts come before the screen's, and `app_flush` overlays them for a present and puts the screen's own
pixels back afterwards, so a question comes up over the home screen, Settings, an app or a notebook alike. They are
overlaid after Live view takes its copy of the present: nothing of them is streamed. While a sheet is up, its contacts
are its own: a tap answers only once its frame has reached the panel (`app_asked_seen`), and no stroke starts under
it. Its keys are its own too, before any keyboard, app or shortcut (`linkui_key`): Esc and the device's Back answer
Cancel, Decline or Don't allow (Done on Paired computers), once the frame has reached the panel; any other key or
controller button does nothing, Enter too. A key never says yes: Confirm, Allow and Import are taps only. A key from
Live view's browser (a phone watching through Share) does nothing while a sheet is up either: it is dropped, and the
screen under the sheet does not turn its page meanwhile (`live_keys_tick`).

- **Pair a computer** opens the pairing card, with the link on only (with it off, a toast says to turn it on first;
  with 8 computers paired, to forget one first). While it is open Live view's state is `LIVE_PAIRING`, as for Share's
  card. Cancel, Done, the link going off and sleep close the card and end the attempt under way
  (`link::pair_card_close`).
- **Paired computers** lists each paired computer with its name, the day it paired and the day it was last seen and
  a Forget button, then Forget all, which asks first (`link::peers`, `link::forget`, `link::forget_all`). It opens
  with the link off too, so a computer can be forgotten without turning the link on. A computer's ask to watch does
  not wait behind it: the list closes and the question comes up in its place, at the next lift (Forget all's
  question is answered first, as the pairing card is).
- **A paired computer's PDF** comes up only after 1.5 s without input (`QUIET_MS`), never under a contact. Each
  question has a number of its own: a sheet goes as soon as the question it shows is no longer the one asked, however
  alike the next one looks, and its answer goes to that question alone.
- The name the link announces is the device's own (`library::device_name`), given to the link once the link is on
  (`link::set_device_name`).

## Shared building blocks (2.1, lane L0)

The 2.1 plan builds a few pieces once, for every later lane to reuse (no second one grows beside them).
Lane L0 adds them with nothing visible: each keeps what the Scribe showed before.

- **One hold, `ui::HOLD_MS` (600 ms).** Every touch hold that offers a control's choices reads it: the link
  hold and Select's paste hold in the editor, the Library's row hold, the Pages view's card hold (its drag
  hold is `HOLD_MS / 2`), the Links bar's, a package's PRESS (`kithost.rs` `KitPointer`), and a saved pen in the
  tool picker (2.4, its Rename and Delete). Not the pen dwell for shapes (a setting), the pen button's
  1200 ms, the power key's 4 s or the keyboard's repeat. rust/tests/test_ui.rs `every_hold_reads_hold_ms`
  fails on a hold of its own number.
- **One popout's place, `popout.rs` `popout_place(w, h, anchor, screen, avoid)`.** A card beside what was
  held: right of the anchor, then left, below and above, each clamped 20 px into the screen on its free axis.
  `avoid` lists what it keeps clear of: the first is a side panel (a candidate that meets it slides sideways
  to its nearer side, and it is the first given up when nothing else fits), the rest are never covered when
  any place avoids them; the last resort is the right place clamped, moved below each of the rest it meets.
  The long-press card passes `[panel, clock corner]` and places exactly as `linkcard_place` did
  (tests/test_popout.rs compares the two over 190,000 cases); the quick size card passes the same and the
  Library's item cards (2.2) will pass nothing. The popout's chips, contacts, refreshes and keys are the quick
  size card's (below).
- **One notice that stays until ready, `app_notice(a, key, text)` until `app_notice_clear(a, key)`** (app.rs).
  Drawn like a toast, in the toast's place above `toast_floor`, overlaid for its presents and never stored in
  `App.screen`. A new text redraws it at most once every 2 s (`NOTICE_EVERY_MS`) by one Ui of its rect,
  presented after the flush the way the clock corner presents itself, never counted in
  `ui_refreshes_since_full` (whose 30th Ui is a Full); a flush that reaches its place anyway carries it; it
  waits while the pen is down. Clearing it repaints its rect by one Ui, also uncounted. A toast takes its place
  for the toast's time (the toast's own refresh repaints where it was) and it returns in the refresh that takes
  the toast down. One shows at a time: the screen in front's own key (FontCheck, Loading, Previews, on the
  screen that asked), then Book (every screen), then Import (the Library). The screen guard leaves it out of
  its comparison (`app_overlay_rect`) and Live view's toast layer shows it when no toast does. Its texts are
  its users': KOReader's book ("Adding book pages: %d of %d", made every 600 ms by `book_progress`) is its
  first, so a long book no longer flashes the panel about every 18 s. Probes `notice`, `notice.key`.
- **One name order, `store::name_cmp`.** `cmp_name`'s accent folding with `natural_cmp`'s digit runs
  ("Álgebra 2" before "Álgebra 10"); equal so, the bytes decide, a total order. For the file browser, the
  order of a PDF import and the font list. The Library's folders keep `cmp_name` and an import folder's
  pictures `natural_cmp`.
- **One storage layer, `fsview.rs`** (its reading side; browser.md 8 and 9 in the 2.1 plan). The root is
  `/mnt/us` on the Kindle (when Grimoire's folder is inside it), elsewhere `GRIMOIRE_STORAGE` (compiled out
  of the Kindle build; never `/`). A `StoragePath` is a checked path relative to it, under 600 bytes, of
  byte names. The walk opens each component with `openat(O_DIRECTORY|O_NOFOLLOW)` from the one before and
  the file with `O_NOFOLLOW|O_NONBLOCK`, so a link anywhere fails and a FIFO never waits; each folder must be
  on the root's device, and Grimoire's notebooks (for a pick also its PDFs and trash) are refused by `st_dev`
  and `st_ino` whatever the case of the name. Zones by name in any case: the system's folders, dot-entries,
  `*.sdr`, a name ending in a dot or a space (no name on the Kindle's storage ends so) and Grimoire's own refused;
  its import, templates, photos, fonts and notes writable; the rest read-only. The refused folders are recognised by
  identity as well as by name: `FsStorage::open` notes the `st_dev` and `st_ino` of the system's folders at the
  root and of Grimoire's own refused folders (`FsStorage.refused`), and the walk refuses a folder that has one of
  them, whatever name reached it. Every caller of the walk has this: Files, the picker, a home, a font the
  settings name, a PDF KOReader hands over by its path, and the jobs.
  `FsListing` reads names and `d_type` only, at most 5,000, in slices of at most 20 ms with the folder kept
  open between ticks, links and refused entries left out; stats (`fstatat`, no link followed) only for the
  rows asked, in slices. Free space: a big job leaves 100 MB; under 200 MB is "nearly full". The log has
  counts and timings, never a name. Its writes (rename, trash, restore, copy) came in 2.2: "Files' storage
  writes (2.2)", below.
- **The Library reads each notebook.ini once.** `reload` lists the notebooks and takes their folders from
  that list (`store_list_folders_from`), as the notebook picker and the share server's index do; it read
  each twice (500 notebooks: 1,000 reads on FUSE at each enter).

## Quick sizes (2.1, lane L1)

A pen button on the toolbar held `HOLD_MS` (600 ms), with a finger or the nib, opens a card beside it
(`quicksize.rs`, hosted by the editor like the long-press card): the tool's name and its width now, five chips
of widths in millimetres, each with a short stroke of that tool's own brush at the view's zoom (no Pen feel chip:
Pen feel stays in the tool picker and Settings); the eraser's card has rings in screen millimetres and a second row, Whole strokes / Precise / Area (the third since 2.4, issue #399). The Spray's card has a second row of its patterns, the highlighter's (2.4, #400) a second row of its two tips, its own edge and the Shader, each a stroke of that tool over its name. The buttons:
a pinned pen, the eraser and the tool button while it shows a pen (not the grid, the lasso or the folded box).
The hold makes that pen the pen in use as its tap would (Select mode ends; the eraser in use stays), and the
lift after a hold never acts. The contact that opened the card (`Owner::QuickSize`, 22) may slide onto a chip
and lift there once it has moved past the 30 px slop; a tap on a chip picks it; a pick closes the card. Outside,
a finger closes it at the lift and the nib at its down (its stroke swallowed), the clock corner keeps its tap,
Esc and Close menu close it, a turn or wake closes it silently. It counts as a sheet (`sheet_open`), and
`editor_pen_not_ink` is true while it is up, so Live view's fast ink never previews a contact on it.

A pick writes the tool's `size_max_mm` (the chip's width, `PRESETS`; the label) and `size_min_mm`, and nothing
else: no page, no history step, no new key. The min is the chip's width times the tool's current min/max ratio,
rounded to 0.01 and clamped to 0.10 .. the width (a constant-width tool stays min = max; a max that is 0 or not
finite falls back to the tool's default ratio), so a pressure range tuned in Pen feel is kept; the other eleven
fields are untouched. The rounding and the 0.10 floor mean a run of different picks can drift the min a little.
The lit chip is the one whose width is `size_max_mm` within 0.005, whatever the min. The chips, full-pressure
widths in mm, smallest first (pens: the ISO sqrt(2) pen-width series, each step about 1.4x; the Ink pen: its
own steps of about as much, with its default 0.55 in the middle; the mechanical pencil: lead sizes; the eraser: doubling, screen mm, 12 the format's largest); a tool's default max is always
one of them (`tool_params_default`, brush.rs; `settings_version` 4 moves a pair still at its old default, FORMAT.md).

**The Pencil's grades (2.4, issue #393).** The Pencil's chips are pencil grades, 2H, HB, 2B, 4B and 6B (`PENCIL_GRADES`,
quicksize.rs), and say the grade where the others say millimetres: the chips, the card's header and the size keys'
toast ("Size: 2B"). A grade writes five pen-feel values together: both widths, both darknesses and the grain (harder
is finer, lighter and grainier; softer broader, darker and filled), and leaves the other eight. Nothing new is
stored: the grade lit is the one all five values match within 0.005, and a pencil tuned in Pen feel to no grade
shows its width in the header and the toast, with no chip lit. HB is the Pencil's default exactly. The names are
not translated. The mechanical pencil keeps lead widths.

| Tool | 1 | 2 | 3 | 4 | 5 |
|---|---|---|---|---|---|
| Pencil (grades, below) | 2H 0.28 | HB 0.35 | 2B 0.45 | 4B 0.55 | 6B 0.7 |
| Mechanical pencil | 0.3 | 0.5 | 0.7 | 0.9 | 1.3 |
| Charcoal | 0.5 | 0.7 | 1.0 | 1.4 | 2.0 |
| Ballpoint | 0.25 | 0.35 | 0.5 | 0.7 | 1.0 |
| Ink pen | 0.28 | 0.4 | 0.55 | 0.8 | 1.1 |
| Marker | 0.7 | 1.0 | 1.4 | 2.0 | 2.8 |
| Fountain pen | 0.5 | 0.7 | 1.0 | 1.4 | 2.0 |
| Calligraphy pen | 1.0 | 1.4 | 2.0 | 2.8 | 4.0 |
| Highlighter | 2.0 | 2.8 | 4.0 | 5.6 | 8.0 |
| Shader | 2.8 | 4.0 | 5.6 | 8.0 | 11 |
| Eraser | 1 | 2 | 4 | 8 | 12 |

(The fineliner, offered nowhere since 2.3.0-beta.2, keeps its row in `PRESETS`: 0.25, 0.35, 0.5, 0.7, 1.0.)

A tip picked on the highlighter's card (2.4, #400) becomes the highlighter's tip (`highlighter_tip`, FORMAT.md) and
the pen in use, and the card stays up as that tip's: the Shader's chips are its own and write the Shader's
`size_max_mm`, never the highlighter's. The tool picker keeps nine pens in three rows; while the Shader is the tip,
the picker's Highlighter (drawn selected while the Shader is in use), key 9, next and previous tool, a pinned
highlighter and `side_button` 2 draw with it (store.rs `settings_tool_pen`), and Pen feel shows its values on the
Highlighter's tab ("Pen feel: Shader"). Every place that holds a pen (`current_tool`, `draw_tool`, the pins,
`before_eraser`) holds the tip in use (`settings_highlighter_tip_set`), so a file that names the Shader there opens
with the Shader as the tip.

 `settings_save`
runs a pass of the loop after the card's close was presented (`qs_save`). White ink shares its pen's sizes (the
samples are white on black). The first time Pen feel opens from the toolbar a toast says how to find the card
(hints bit 9, FORMAT.md).

Refreshes (no display call is added; MXCFB_WAIT_FOR_UPDATE_SUBMISSION is never involved):

| Moment | Waveform | Rect |
|---|---|---|
| a pen button pressed | DU at once (`app_press_feedback`) | the button |
| the hold reached: button let go, pen picked, card drawn | Ui, one present | the card with the button, or with the whole panel when the pen changed |
| a chip entered while sliding, or pressed | DU at once | the chip |
| a chip left while sliding | Ui (GL16 turns its black back to white exactly; a DU would leave issue #11's trace) | the chip |
| picked, or closed | Ui | the card |
| settings.ini written | none | |

## Saved pens (2.4, issue #397)

The pen in use, saved under a name and picked again later: its tool, its tip variant, the 13 pen-feel fields
(`ToolParams`) and white ink (`store.rs` `SavedPen`, `settings_saved_*`; drawn by `savedpens.rs`, hosted by the
editor's tool picker). Settings only: no page, no history step, no page format change.

**The simple write.** Picking a saved pen writes its fields into its tool's own pen feel (`settings.tools[tool]`),
`white` into the ink, and the tool into `current_tool` (`settings_saved_pick`), as a quick size writes a width.
There is no second, active preset beside the tool's own settings: Pen feel, the quick sizes card, every stroke
and an older version all see one pen feel per tool, and nothing has to say which preset a stroke was drawn with.
So a saved pen is "in use" exactly while its tool is the pen in use, the ink matches and the tool's 13 fields
equal its own within 0.00005 (`settings_saved_in_use`, the `%.4f` that settings.ini writes): tuned on in Pen feel
or by a quick size, it is no longer lit, and a tap brings it back. The saved pen itself changes only by Rename
(its name) or Delete; there is no Save over in this version. The pick sets `draw_tool` to its tool (the tool
button shows it) unless the saved pen or its tool is pinned, as a tool's pick does.

**The tip.** Recorded (`tip`, `brush_tip_current` when saved) and, for the Spray, applied: its tip is its pattern
(#389, `spray_pattern` when it was saved), which a pick makes the pattern new Spray strokes take again
(`brush_spray_pattern_set`), and a saved Spray is in use only in its pattern. For the other tools this build has no
per-tool tip choice, so every stroke of a tool takes its one tip; the field is there so a later version with a tip
choice can read the pens saved now. The Highlighter's tips are tools of their own in memory (#400), so a saved pen holds the
Shader as its tool (12, `shader`, the Shader's own pen feel): picked, it makes the Shader the Highlighter's tip
again (`settings_highlighter_tip_set`: the pen in use, the tool button and a pinned Highlighter), as a saved
Highlighter makes it the edge; its cell shows the Shader's icon and, unnamed, its name.

**The picker's row.** Under the Symmetry row (which is under the ink row, 2.4, #401: the one section whose height
changes goes last, so the rows above it keep their places), 16 px below it and as wide as the grid: a header 78 px
tall, "Saved pens" at the left and Save pen (a plus) at the right, then the saved pens four to a row, 110 px tall and
16 px apart, each its tool's icon (hollow for white ink) and its name on up to two lines. The picker grows by a row
for every four, its top moved up as far as it must, as before: with the nine pens in three rows (#400) and the
Symmetry row it is 998 px tall with no saved pen and 1,376 px with the 12, which fits the 1404x1872 screen upright and
sideways (1,384 px inside its margins). On a screen too short for every row (the owner's yes of 2026-12-07) the
section shows as many whole rows as fit, never fewer than one (`savedpens_rows`), each its usual height, and scrolls:
a drag that comes down on the rows and goes past the slop (`press_move`'s 30 px) moves them a row for every 126 px
(a row and its gap) it goes up or down, held to the rows there are, and picks nothing (`saved_rows_drag`; the hold
does not come either); a contact that stays within the slop is a tap and picks the pen under it, as before. A thin
bar in the picker's right margin, as tall as the rows shown, shows which rows those are (a black thumb over a light
track; none while every row shows). The picker opens at the first row; a pen saved puts its row, the last, in view.
Save pen is
disabled in Pin mode and while the eraser is in use. A cell is Selected while it is the pen in use (in Pin
mode, while it is pinned).

- **Save pen**: a keyboard docked along the bottom (`Owner::SavedName`, 25) titled "Name the saved pen", with
  the tool's next free name offered ("Pencil 1", "Pencil 2") and selected, so typing replaces it. Done saves it
  (an emptied name takes the offered one); Cancel, Back, Close menu or a contact outside the keyboard (a finger
  at its lift, the pen at its down, swallowed) keep nothing. The first pen saved shows a toast once, "Hold a
  saved pen to rename or delete it." (hints bit 10). At the cap, a toast says the pens are full instead.
- **A tap** on a cell picks it and closes the picker (Select mode ends, as for a tool).
- **A hold** (`HOLD_MS`, editor_tick; the lift does nothing) turns the header into Rename, Delete and Done for
  that pen, its cell drawn with the thick edge. Any other tap on the picker only lets it go. Rename opens the
  keyboard titled "Rename the saved pen" with the name there to edit (an emptied name keeps the old one);
  Delete removes the pen at once (unpinned with it; no question, as the pen feel it holds is a few numbers, and
  the tool keeps whatever its own settings are); Done lets it go.
- **Pin mode**: a tap pins or unpins it, under the pinned tools. The two lists share the toolbar's three places
  (`settings_pins_total`): with three taken, the "Toolbar full" toast, as for a tool. Unpinned while it is the pen
  in use, its tool goes to the tool button (unless that tool is pinned), as a pinned tool's does.

**On the toolbar.** A pinned saved pen is a button under the pinned tools, its tool's icon over its name (one
line, shrunk to 0.6 of its size, then cut short). Selected while it is the pen in use; while one is, the tool
button and a pinned tool of the same tool draw plain, so one button is lit. Its tap picks it (from the eraser
too). The tool button's first tap then picks the tool button's pen, as with a pinned tool in use. The pen the
eraser goes back to counts as on the panel when a pinned saved pen has its tool (`panel_eraser_back`), and a
notebook that opens keeps such a pen in use. Next and previous tool, and the quick sizes card, still go by the
tools alone (BACKLOG.md).

**The cap.** 12 (`SAVED_PENS_MAX`): three rows of the picker, which then still fits the shortest screen turned
sideways; a name is at most 47 bytes (`SAVED_PEN_NAME_LEN`), and a pen number at most 999.

**settings.ini** (FORMAT.md, `saved_pen.<n>.<field>` and `panel_saved_pens`): each pen's lines by its number,
which never changes and is never reused while a line has it, so a later version's pens and fields can be carried
beside this one's. A file without saved pens gains no line; older versions keep the lines as ones they do not
know. Probes: `editor.saved_pens`, `editor.saved_pins`, `editor.saved_in_use`, `editor.saved_focus`, `editor.saved_rows`,
`settings.saved_pen.<n>.<field>`, `settings.panel_saved_pens` (SIM.md). Tests: rust/tests/test_store.rs
`saved_pens`, rust/tests/test_format.rs `saved_pens_carried`, `savedpens.rs`'s unit tests, and the scenarios
z_saved_pens_1_save (save, pick, pin, hold, rename, delete) and z_saved_pens_2_reload (read back, the shared cap).

Refreshes: the picker's own (Ui) for a save, a rename, a delete, a hold and its release, each over the picker's
old and new rect; the keyboard's typing as every keyboard's (fast, then one GL16 when typing pauses); a pin as
a tool's pin (the panel and the picker, Ui).
