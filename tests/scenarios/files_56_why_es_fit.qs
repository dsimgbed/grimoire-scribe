# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_documents_tree.py
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# The line a Files card says where it has no Rename and Delete (issue #476; 2.4, issue #484) in Spanish, checked for
# fit, upright and sideways: the Kindle's documents folder ("Archivos no borra una carpeta que usa el Kindle."), the
# storage's own Downloads ("Archivos solo borra en Documentos y en las carpetas de Grimoire para tus archivos.") and
# Grimoire's own folder ("Archivos no borra una carpeta que usa Grimoire."). The taps are files_55_why_no_delete's.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.All_storage
wait 300
expect files.order is documents|Downloads|grimoire
tap library files.more.1
wait 300
expect files.card is folder
expect files.card.why is Archivos no borra una carpeta que usa el Kindle.
shot 01-documents
tap library files.card.cancel
wait 200
tap library files.more.2
wait 300
expect files.card is folder
expect files.card.why is Archivos solo borra en Documentos y en las carpetas de Grimoire para tus archivos.
shot 02-downloads
tap library files.card.cancel
wait 200
tap library files.more.3
wait 300
expect files.card.why is Archivos no borra una carpeta que usa Grimoire.
shot 03-grimoire
tap library files.card.cancel
wait 200
rotate 1
wait 400
tap library files.more.1
wait 300
expect files.card is folder
expect files.card.why is Archivos no borra una carpeta que usa el Kindle.
shot 04-documents-sideways
tap library files.card.cancel
wait 200
tap library files.more.2
wait 300
expect files.card.why is Archivos solo borra en Documentos y en las carpetas de Grimoire para tus archivos.
shot 05-downloads-sideways
tap library files.card.cancel
wait 200
tap library files.more.3
wait 300
expect files.card.why is Archivos no borra una carpeta que usa Grimoire.
shot 06-grimoire-sideways
quit
