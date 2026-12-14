#!/usr/bin/env python3
"""The page swipe scenarios' trees (2.4, issue #440: tests/scenarios/z_swipe_pages_*.qs). Never touches a user's data.

swipe_pages_tree.py --books N ROOT: in the data root ROOT, N blank notebooks k000, k001, ... ("Book 0", ...) at the
Library's top, each saved a second after the one before (so Book N-1 is the first card).

swipe_pages_tree.py --files ROOT: in the storage root ROOT (a "# storage: 1" scenario's), documents/Many holding the
folder Inner and the PDFs p01.pdf to p30.pdf (by name, Inner first): three screens of rows upright, more sideways."""
import os
import pathlib
import struct
import sys

args = sys.argv[1:]
root = pathlib.Path(args[-1])
if args[0] == '--books':
    blank = struct.pack('<4sHHIII', b'QPG1', 1, 4, 1860, 2480, 0)
    for k in range(int(args[1])):
        book = root / 'notebooks' / f'k{k:03d}'
        book.mkdir(parents=True, exist_ok=True)
        (book / 'notebook.ini').write_text('# Grimoire notebook\nname=Book %d\nfolder=\npaper=4\ncreated=1\n'
                                           'modified=%d\nlast_page=0\nnext_page_id=2\npage_w=1860\npage_h=2480\n'
                                           'pages=1\n' % (k, 1000 + k))
        (book / 'p1.qpg').write_bytes(blank)
elif args[0] == '--files':
    many = root / 'documents' / 'Many'
    (many / 'Inner').mkdir(parents=True, exist_ok=True)
    (many / 'Inner' / 'inside.pdf').write_bytes(b'%PDF-1.4\n' + b'x' * 100)
    T = 1790000000
    for n in range(1, 31):
        p = many / f'p{n:02d}.pdf'
        p.write_bytes(b'%PDF-1.4\n' + b'x' * (100 + n))
        os.utime(p, (T - n, T - n))
else:
    sys.exit('usage: swipe_pages_tree.py --books N ROOT | --files ROOT')
