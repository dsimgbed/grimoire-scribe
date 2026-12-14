#!/usr/bin/env python3
"""Deterministic metadata-only map fixtures. Never touches a user's data root.

tests/map_fixture.py COUNT ROOT: one notebook of COUNT pages (map-fixture).
tests/map_fixture.py --library BOOKSxPAGES ROOT: a library for the Graph of all notebooks (2.0.0-beta.2):
BOOKS notebooks lib000, lib001, ... (folder Library, "Book N"), PAGES pages each (ids 1..PAGES, as every
notebook starts at 1), a name on every tenth page. In each: page 1 links to its page 2 and to page 2 of the
next notebook (the last to the first's), page 3 links to the Index; with more than 20 pages, about 1.1 links
a page more from a seeded generator, one in twenty to another notebook.
tests/map_fixture.py --groups CASE ROOT: small libraries for the notebooks' names in the Graph of all notebooks
(2.4.0, issue #381), each notebook with its own id (the time it was made: the order the Graph arranges them in):
  two     two notebooks, each one group of linked pages (6 and 5), and a notebook with no links
  split   one notebook with two separate groups (5 and 4 linked pages), and a notebook with no links
  small   one notebook with one group of 3 linked pages, and a notebook with no links
  pair    one notebook with one linked pair, and a notebook with no links
  histG1  split's notebook with its first group only (the history's first visit)
  addG2   its second group's links added to a root histG1 left (its Graph laid out and kept)
  mixed   a library shaped like a real one: 6 notebooks, 22 linked pages in 6 groups (a hub of 6, a star of 4 and a
          pair in one notebook, a chain of 5 across two notebooks joined by one link, a group of 3, a pair)
  grow    on a root mixed left: the oldest notebook's pair grows by two linked pages
  addnb   on a root mixed left: a notebook made later, with a linked pair"""
import pathlib,struct,sys
blank=struct.pack('<4sHHIII',b'QPG1',1,4,1860,2480,0)

def notebook(root,nid,name,folder,pages,names,links,last_page=0):
    book=root/'notebooks'/nid
    book.mkdir(parents=True,exist_ok=True)
    (book/'notebook.ini').write_text('# Grimoire notebook\nname=%s\nfolder=%s\npaper=4\ncreated=1\nmodified=1\nlast_page=%d\nnext_page_id=%d\npage_w=1860\npage_h=2480\npages=%s\n'%(name,folder,last_page,max(pages)+1,','.join(map(str,pages))))
    for i in pages:(book/f'p{i}.qpg').write_bytes(blank)
    (book/'nav.ini').write_text('# Grimoire page names\n'+''.join(f'name.{p}={t}\n' for p,t in names))
    (book/'links.ini').write_text('# Grimoire links\n'+''.join(f'link.{a}={seed:08x},{t}\narea.{a}={seed:08x},300,{500+(seed%5)*300},400,200\n' for a,seed,t in links))

def library(root,spec):
    books,pages=map(int,spec.split('x'))
    state=[20261102]
    def rnd(n):
        state[0]=(state[0]*6364136223846793005+1442695040888963407)%(1<<64)
        return (state[0]>>33)%n
    for k in range(books):
        nid=f'lib{k:03d}'
        nxt=f'lib{(k+1)%books:03d}'
        links=[(1,1,'p2'),(1,2,f'n:{nxt}:p2'),(3,3,'index')] if pages>=3 else []
        if pages>20:
            seen=set()
            for s in range(int(pages*1.1)):
                a=1+rnd(pages)
                if rnd(20)==0 and books>1:
                    o=rnd(books)
                    if o==k:o=(o+1)%books
                    t=f'n:lib{o:03d}:p{1+rnd(pages)}'
                else:
                    t=f'p{1+rnd(pages)}'
                if (a,t) in seen or t==f'p{a}':continue
                seen.add((a,t));links.append((a,10+s,t))
        notebook(root,nid,f'Book {k}','Library',list(range(1,pages+1)),[(p,f'Topic {k}.{p}') for p in range(1,pages+1,10)],links)

# --groups: id, name, page count, {page: Index name}, [(from page, to page, or (notebook id, page))]
THESIS=('20261102-083015-3f2a','Thesis Research Journal',14,{2:'Overview',3:'Literature review',5:'Methods',7:'Results',9:'Open questions'},
        [(2,3),(2,5),(2,7),(5,7),(7,9),(9,2),(3,12),(12,5)])
GARDEN=('20261115-174402-9c41','Garden Plans 2027',9,{1:'Layout',2:'Seeds to buy',4:'Raised beds',6:'Watering'},[(1,2),(1,4),(4,6),(2,6),(6,8),(8,1)])
DAILY=('20261020-210011-77d0','Daily Journal',20,{},[])
P_G1=[(1,2),(2,3),(3,4),(4,1),(2,6),(6,3)]
P_G2=[(10,11),(10,13),(11,13),(13,15)]
PHYSICS=('20261108-130944-5e1b','Physics Lecture Notes',18,{1:'Kinematics',2:'Forces',3:'Energy',4:'Momentum',10:'Optics',11:'Lenses',13:'Mirrors'},P_G1+P_G2)
MEAL=('20261112-071230-c0d4','Weekly Meal Planner',7,{1:'Recipes',2:'Shopping list'},[(1,2),(2,3),(3,1)])
SKETCH='20260614-101500-5a7e'
MIXED=[(SKETCH,'Sketchbook',24,{3:'Pendulum',4:'Spring'},[(3,4)]),
       ('20260903-191200-8b21','Travel 2026',12,{1:'Itinerary',5:'Packing list'},[(1,5)]),
       ('20261102-083015-3f2a','Thesis Research Journal',16,{2:'Overview',3:'Literature review',5:'Methods',7:'Results',9:'Sources'},
        [(2,3),(2,5),(2,7),(2,9),(2,12),(5,7)]),
       ('20261108-130944-5e1b','Physics Lecture Notes',18,{1:'Kinematics',2:'Forces',4:'Energy'},[(1,2),(2,4),(4,(SKETCH,3))]),
       ('20261112-071230-c0d4','Weekly Meal Planner',7,{1:'Recipes',2:'Shopping list',3:'Week 3'},[(1,2),(2,3),(3,1)]),
       ('20261115-174402-9c41','Garden Plans 2027',10,{1:'Layout',2:'Tomatoes',4:'Seeds to buy',6:'Raised beds',8:'Compost',9:'Watering'},
        [(1,2),(1,4),(1,6),(8,9)])]
GROWN=('20260903-191200-8b21','Travel 2026',12,{1:'Itinerary',5:'Packing list',6:'Day 1',7:'Day 2'},[(1,5),(1,6),(6,7)])
LATER=('20261201-090000-4d2e','Field Recordings',6,{1:'Harbour',2:'Market'},[(1,2)])

def group_book(root,book,links=None,last_page=1):
    nid,name,count,names,own=book
    targets=[(a,f'n:{b[0]}:p{b[1]}' if isinstance(b,tuple) else f'p{b}') for a,b in (own if links is None else links)]
    notebook(root,nid,name,'',list(range(1,count+1)),sorted(names.items()),[(a,0x1000+k,t) for k,(a,t) in enumerate(targets)],last_page)

def groups(root,case):
    books={'two':[THESIS,GARDEN,DAILY],'split':[PHYSICS,DAILY],'small':[MEAL,DAILY],'pair':[(MEAL[0],MEAL[1],7,{1:'Recipes'},[(1,2)]),DAILY],
           'mixed':MIXED,'grow':[GROWN],'addnb':[LATER]}
    if case=='histG1':
        group_book(root,PHYSICS,links=P_G1);group_book(root,DAILY)
    elif case=='addG2':
        group_book(root,PHYSICS)
    elif case in books:
        for b in books[case]:group_book(root,b,last_page=2 if b[1]=='Thesis Research Journal' else 1)
    else:
        sys.exit('unknown case '+case)
    return case in ('addG2','grow','addnb')

root=pathlib.Path(sys.argv[-1])
if sys.argv[1]=='--groups':
    # (a later visit's change, on a root the first left: its settings are there already)
    if groups(root,sys.argv[2]):sys.exit(0)
elif sys.argv[1]=='--library':
    library(root,sys.argv[2])
else:
    count=int(sys.argv[1])
    names=[3,7,11,15,19,23] if count==40 else []
    links=[]
    if count==40:
        for i in range(3,26):links.append((i,1,3+(i-2)%23))
        for i in range(3,10):links.append((i,2,i+7))
    elif count!=250:
        for i in range(1,count+1):
            for seed,step in [(1,1),(2,31)]:links.append((i,seed,1+(i-1+step)%count))
    notebook(root,'map-fixture','Map fixture','',list(range(1,count+1)),[(i,f'Section {i}') for i in names],[(a,seed,f'p{b}') for a,seed,b in links],last_page=2)
(root/'shortcuts.ini').write_text('key.k=links\nkey.b=go-back\nkey.x=close-menu\nkey.m=index-map\n')
with (root/'settings.ini').open('a') as f:f.write('\nshortcuts_enabled=1\nmirror_pdf=0\nstatus_mode=1\n')
