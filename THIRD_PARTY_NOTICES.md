# Third-party notices

Sloppy Balloon's own code is MIT licensed (see `LICENSE`). It includes or is derived
from the following works, each under its own licence.

## Microsoft Comic Chat

- Source: <https://github.com/microsoft/comic-chat>
- Licence: MIT, Copyright (c) Microsoft Corporation (full text below).
- Used here:
  - **Character and background art** (`balloon/data/art/`). The `.avb`/`.bgb` files
    from `v2.5-beta-1/comicart` and `v2.5-beta-1/artpack1` were converted to images
    (via the cyd-comicchat project) and then traced to vector outlines with potrace
    (`tools/vectorize_art.py`) so they stay sharp at any size; the backgrounds were
    re-rendered at a higher resolution the same way. This is a mechanical conversion
    of the original drawings, not a redraw.
    Characters © 1996–1998 Microsoft Corporation. The original set credits Jim Woodring
    as artist; its folders keep the file's copyright line as `COPYRIGHT.txt`. The Art
    Pack 1 characters (kevin, kwensa, maynard, rebecca, sage, scotty) carry no credit line.
  - **Behaviour** reimplemented from the client source: the emotion rules
    (`textpose.cpp`, `chat.rc` `ID_RULE_*`), panel and balloon layout
    (`panel.cpp`, `balloon.cpp`), the `# Appears as` protocol (`protsupp.cpp`).

"Microsoft" and "Comic Chat" are trademarks of Microsoft Corporation. This is an
independent fan project, not affiliated with or endorsed by Microsoft.

```
MIT License

Copyright (c) Microsoft Corporation.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED *AS IS*, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## Comic Relief font

- Source: <https://github.com/loudifier/Comic-Relief> (also on Google Fonts)
- Licence: SIL Open Font License 1.1, Copyright 2013 The Comic Relief Project Authors.
- Used here: `balloon/data/fonts/ComicRelief-*.ttf`, unmodified; full licence in
  `balloon/data/fonts/OFL.txt`. Comic Relief is a metric-compatible replacement for
  Comic Sans MS, the font Comic Chat used.

## Hyphenation patterns

- Source: <https://github.com/hyphenation/tex-hyphen> (`hyph-utf8`)
- **Dutch** (`balloon/data/hyph/hyph-nl.*`): Copyright (C) 1996 Piet Tutelaers, MIT licence.
- **US English** (`balloon/data/hyph/hyph-en-us.*`): Copyright (C) 1990, 2004, 2005 Gerard D.C. Kuiken,
  based on Frank Liang's patterns. "Copying and distribution of this file, with or
  without modification, are permitted in any medium without royalty provided the
  copyright notice and this notice are preserved."
- The original file headers with the full notices are kept as
  `balloon/data/hyph/hyph-*.header.txt`; the patterns themselves are in `balloon/data/hyph/hyph-*.pat.txt`.

## Comic engine

The comic layout (`balloon/comic/`) is a Python port of the comic engine of the
WHY2025 badge Comic Chat app (`why2025-tanmatsu`, `apps/why-comicchat`) and the
cyd-comicchat project, by the same author, MIT licensed.
