# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_select_tree.py
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# env: GRIMOIRE_FILES_ITEM_MS=300
# The selection's texts (2.4, issue #481) in Spanish, checked for fit, upright and sideways: a card's Select, the bar
# (its count, Marcar todos and Desmarcar todos, Borrar, Listo; in the Trash place Restaurar and Borrar para siempre,
# its widest), the Delete question for several, the toast of a batch where an item had changed, the refusal of a
# link, the Restore toast, Delete for good's question, and the staying notice of a long batch (each item made to take
# 300 ms, as on a slow storage), its chips gray but Detener (Stop) in Listo's place; Detener ends it at once, its toast
# saying how many of the 32 went and nothing of the rest, kept by choice (the log's "files: batch stopped"; the unit
# test stop_ends_a_batch_at_once checks the toast whole, as the runner has no "has not").
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Photos
wait 300
tap library files.more.2
wait 300
expect files.card.rows is Usar como plantilla|Renombrar|Borrar|Seleccionar|Cancelar
shot 01-card
tap library files.card.select
wait 300
expect files.bar is 1 seleccionado|Marcar todos|Borrar|Listo
shot 02-bar-one
tap library files.sel.all
wait 300
expect files.bar is 31 seleccionados|Desmarcar todos|Borrar|Listo
shot 03-bar-all
tap library files.sel.delete
wait 500
expect files.card.details is ¿Borrar 31 elementos?
expect files.card.rows is Borrar (los mueve a grimoire/trash)|Conservarlos
shot 04-asked
tap library files.card.cancel
wait 300
tap library files.sel.all
wait 300
tap library files.item.p01.png
wait 300
tap library files.item.p02.png
wait 300
tap library files.item.p03.png
wait 300
expect files.bar is 3 seleccionados|Marcar todos|Borrar|Listo
storage move grimoire/photos/p03.png grimoire/templates/was.png
storage move grimoire/templates/Grid.png grimoire/photos/p03.png
tap library files.sel.delete
wait 500
tap library files.card.delete
waitfor files.batch is 0
wait 300
expect toast is Movidos a grimoire/trash: 2 de 3 elementos. 1 cambió desde que se listó.
shot 05-toast
waitfor toast is
# a link: Show all lists it, and its tap says why
tap library files.show
waitfor files.sorting is 0
tap library files.select
wait 300
tap library files.item.link.png
wait 300
expect toast is Archivos no borra un enlace.
shot 06-link
tap library files.sel.done
wait 300
waitfor toast is
# the Trash place
tap library files.crumb.1
wait 300
tap library files.item.Trash
wait 300
expect files.rows is 4
waitfor files.sub.4 has 2 KB,
tap library files.select
wait 300
tap library files.sel.all
wait 300
expect files.bar is 4 seleccionados|Desmarcar todos|[Restaurar]|Borrar para siempre|Listo
shot 07-trash-bar
tap library files.row.4
wait 300
tap library files.row.3
wait 300
expect files.bar is 2 seleccionados|Marcar todos|Restaurar|Borrar para siempre|Listo
tap library files.sel.restore
waitfor files.batch is 0
wait 300
expect toast is Se restauraron 2 elementos.
shot 08-restored
waitfor toast is
waitfor files.sub.2 has 2 KB,
tap library files.select
wait 300
tap library files.row.2
wait 300
tap library files.sel.purge
wait 500
expect files.card.details is ¿Borrar para siempre?
expect files.card.text is 1 elemento (2 KB) se borrará para siempre.
expect files.card.rows is Borrar para siempre|Cancelar
shot 09-purge-asked
tap library files.card.cancel
wait 300
# sideways: the bar, the Trash place's first
rotate 1
wait 400
tap library files.sel.all
wait 300
expect files.bar is 2 seleccionados|Desmarcar todos|[Restaurar]|Borrar para siempre|Listo
shot 10-trash-bar-sideways
tap library files.sel.purge
wait 500
expect files.card.details is ¿Borrar para siempre?
shot 11-purge-asked-sideways
tap library files.card.cancel
wait 300
tap library files.sel.done
wait 300
tap library files.crumb.1
wait 300
tap library files.item.Photos
wait 300
tap library files.more.3
wait 300
expect files.card.rows is Usar como plantilla|Renombrar|Borrar|Seleccionar|Cancelar
shot 12-card-sideways
tap library files.card.select
wait 300
tap library files.sel.all
wait 300
expect files.bar is 32 seleccionados|Desmarcar todos|Borrar|Listo
shot 13-bar-sideways
tap library files.sel.delete
wait 500
expect files.card.details is ¿Borrar 32 elementos?
shot 14-asked-sideways
tap library files.card.cancel
wait 300
# upright, the 32 go: a long batch's staying notice and its Stop
rotate 0
wait 400
expect files.bar is 32 seleccionados|Desmarcar todos|Borrar|Listo
tap library files.sel.delete
wait 500
tap library files.card.delete
waitfor notice has Moviendo a la papelera:
expect notice has de 32...
expect files.bar is 32 seleccionados|[Desmarcar todos]|[Borrar]|Detener
shot 15-notice
tap library files.sel.stop
waitfor files.batch is 0
expect files.selecting is 0
expect toast has Movidos a grimoire/trash:
expect toast has de 32 elementos.
shot 16-stopped
quit
