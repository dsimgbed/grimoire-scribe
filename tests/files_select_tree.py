#!/usr/bin/env python3
# Plants the tree the Files selection scenarios (tests/scenarios/files_57_select_pages.qs to files_63_select_es_fit.qs,
# 2.4, issue #481) work on, in the storage root a "# storage:" scenario runs on: three notebooks (Alpha and Beta at
# the Library's top, Gamma in School); grimoire/photos holding the folder Trip and the pictures p01.png to p30.png,
# 1 KB each (31 rows: three screens of twelve upright, four of eight sideways), and the link link.png (listed with
# Show all only); grimoire/import holding the pictures a.png, b.png and c.png (loose pictures, which no import takes);
# grimoire/templates holding Grid.png (2 KB), the picture a writer swaps in; and a trash holding a notebook named Beta
# (5 KB) and a page of Alpha (2 KB). Usage: files_select_tree.py STORAGE_ROOT
import os
import sys

root = sys.argv[1]
g = os.path.join(root, 'grimoire')
T = 1790000000  # 2026-09-21: every time below is before it


def ini(name, folder, n):
    return (f'name={name}\nfolder={folder}\npaper=0\ncreated={T}\nmodified={T + n}\nlast_page=0\n'
            f'next_page_id=2\npages=1\npage_w=1860\npage_h=2480\n')


def notebook(n, name, folder, d=None, total=None):
    d = d or os.path.join(g, 'notebooks', f'20261101-000000-000{n}')
    os.makedirs(d, exist_ok=True)
    text = ini(name, folder, n)
    with open(os.path.join(d, 'notebook.ini'), 'w') as f:
        f.write(text)
    if total:
        # (its one page file pads the folder to exactly `total` bytes)
        with open(os.path.join(d, 'p1.qpg'), 'wb') as f:
            f.write(b'q' * (total - len(text.encode())))


def put(path, size, age):
    p = os.path.join(root, path)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, 'wb') as f:
        f.write(b'x' * size)
    os.utime(p, (T - age, T - age))


notebook(1, 'Alpha', '')
notebook(2, 'Beta', '')
notebook(3, 'Gamma', 'School')
for d in ['import', 'templates', 'photos', 'trash']:
    os.makedirs(os.path.join(g, d), exist_ok=True)
put('grimoire/photos/Trip/p1.png', 100, 400)
for n in range(1, 31):
    put(f'grimoire/photos/p{n:02d}.png', 1024, 100 + n)
os.symlink('p01.png', os.path.join(g, 'photos', 'link.png'))
for n in ['a', 'b', 'c']:
    put(f'grimoire/import/{n}.png', 1024, 300)
put('grimoire/templates/Grid.png', 2048, 300)
notebook(4, 'Beta', '', os.path.join(g, 'trash', f'20261101-000000-0004-{T - 4000}'), 5120)
put(f'grimoire/trash/20261101-000000-0001-p3-{T - 5000}', 2048, 5000)
