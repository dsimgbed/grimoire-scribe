"""Three deterministic notebooks (A, B with 9 pages, C with 3 pages) linked A1 -> B1 -> B9 -> C1."""
from pathlib import Path
import struct
import sys

root = Path(sys.argv[-1])
for ident, name, count in [('A', 'Book A', 2), ('B', 'Book B', 9), ('C', 'Book C', 3)]:
    book = root / 'notebooks' / ident
    book.mkdir(parents=True, exist_ok=True)
    pages = ','.join(str(i) for i in range(1, count + 1))
    (book / 'notebook.ini').write_text(
        f'name={name}\nfolder=\npaper=4\ncreated=1\nmodified=1\n'
        f'last_page=0\nnext_page_id={count + 1}\npage_w=1860\npage_h=2480\npages={pages}\n'
    )
    for i in range(1, count + 1):
        (book / f'p{i}.qpg').write_bytes(struct.pack('<4sHHIII', b'QPG1', 1, 4, 1860, 2480, 0))

(root / 'notebooks/A/links.ini').write_text(
    'link.1=00000001,n:B:p1\narea.1=00000001,300,500,400,200\n'
)
(root / 'notebooks/B/links.ini').write_text(
    'link.1=00000001,p9\narea.1=00000001,300,500,400,200\n'
    'link.9=00000002,n:C:p1\narea.9=00000002,300,500,400,200\n'
)
(root / 'shortcuts.ini').write_text('key.b=go-back\nkey.f=go-forward\nkey.x=close-menu\n')
with (root / 'settings.ini').open('a') as f:
    f.write('\nshortcuts_enabled=1\nmirror_pdf=0\n')
