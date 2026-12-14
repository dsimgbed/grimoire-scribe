#!/usr/bin/env python3
# Plants the tree the Files scenarios for the Kindle's documents folder (2.4, issue #484: files_55_why_no_delete,
# files_56_why_es_fit, files_64_documents_pair, files_65_documents_select) work on, in the storage root a "# storage:"
# scenario runs on: a notebook (Alpha); Grimoire's places (import, templates, photos, fonts, a PDF copy in
# PDFs/School, an empty trash); the storage's own Downloads (Daily.pdf), outside documents; and documents, holding
# Books (Dune.pdf and Emma.pdf, each with its sidecar Dune.sdr and Emma.sdr; Notes.txt with none; Shared.pdf and
# Shared.txt, which share Shared.sdr), Shelf (the books b01.pdf to b32.pdf, each with its sidecar: three screens
# upright), Spare (an empty folder, which a script moves into a sidecar's place), the Kindle's dictionaries
# (Oxford.mobi) and Downloads (Got.pdf), and Planner.pdf. A sidecar holds what a reader keeps of the book
# (metadata.<ext>.lua). Usage: files_documents_tree.py STORAGE_ROOT
import os
import sys

root = sys.argv[1]
g = os.path.join(root, 'grimoire')
T = 1790000000  # 2026-09-21: every time below is before it


def put(path, size, age=500):
    p = os.path.join(root, path)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, 'wb') as f:
        f.write(b'%PDF-1.4\n' if path.endswith('.pdf') else b'')
        f.write(b'x' * (size - f.tell()))
    os.utime(p, (T - age, T - age))


def book(path, size):
    put(path, size)
    stem, ext = os.path.splitext(path)
    put(f'{stem}.sdr/metadata{ext}.lua', 100)


d = os.path.join(g, 'notebooks', '20261101-000000-0001')
os.makedirs(d, exist_ok=True)
with open(os.path.join(d, 'notebook.ini'), 'w') as f:
    f.write(f'name=Alpha\nfolder=\npaper=0\ncreated={T}\nmodified={T + 1}\nlast_page=0\n'
            f'next_page_id=2\npages=1\npage_w=1860\npage_h=2480\n')
for d in ['import', 'templates', 'photos', 'fonts', 'PDFs/School', 'trash']:
    os.makedirs(os.path.join(g, d), exist_ok=True)
put('grimoire/PDFs/School/Gamma.pdf', 2000)
put('Downloads/Daily.pdf', 1200)
book('documents/Books/Dune.pdf', 2048)
book('documents/Books/Emma.pdf', 1024)
put('documents/Books/Notes.txt', 300)
put('documents/Books/Shared.pdf', 1024)
put('documents/Books/Shared.txt', 300)
put('documents/Books/Shared.sdr/metadata.pdf.lua', 100)
for n in range(1, 33):
    book(f'documents/Shelf/b{n:02}.pdf', 1024)
os.makedirs(os.path.join(root, 'documents/Spare'), exist_ok=True)
put('documents/dictionaries/Oxford.mobi', 4096)
put('documents/Downloads/Got.pdf', 1500)
put('documents/Planner.pdf', 1000)
