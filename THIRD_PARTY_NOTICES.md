# Third-party notices

## gpui-motion

Transitions and animation (`crates/markview/src/motion.rs`) use
[gpui-motion](https://github.com/1bye/gpui-motion) (crate `gpui-ce-motion`,
its portable core), dual-licensed under the Apache License, Version 2.0 and
the MIT License, with the source available at
https://github.com/1bye/gpui-motion.

## gpui-fast

`vendor/gpui-fast` is a copy of [gpui-fast](https://github.com/longbridge/gpui-fast)
0.1.10 from crates.io, under the Apache License, Version 2.0 (full text in
`vendor/gpui-fast/LICENSE`), changed so tooltips anchor to their element; the
change is described in `vendor/gpui-fast/MARKVIEW.md`. It is no longer
compiled into markview (nothing in the build depends on it); the source stays
in `vendor/` until it is removed or ported.

## gpui-base

`vendor/gpui-base` is a copy of gpui-base 0.8.0 (part of gpui-kit) from
crates.io, under the Apache License, Version 2.0 (`vendor/gpui-base/LICENSE-APACHE`), changed so a read-only
input shows no caret and inline code draws in the mono font; the changes are
described in `vendor/gpui-base/MARKVIEW.md`.

## rusty-mermaid

Mermaid diagrams (`crates/markview-markdown/src/render/mermaid.rs`) are laid out
and drawn by [rusty-mermaid](https://github.com/base58ed/rusty-mermaid), a
Cargo dependency under the MIT License.

## gpui-notion

The block-editing engine in `crates/markview-markdown/src/editor` is copied
from https://github.com/rabden/gpui-notion, with markview's changes listed in
`crates/markview-markdown/src/editor/MARKVIEW.md`, under the MIT License
(full text in `crates/markview-markdown/licenses/gpui-notion-LICENSE`):

```
MIT License

Copyright (c) 2025 orthory
```

## zeron

The Markdown parser, renderer and theme in `crates/markview-markdown`
(`src/parse/`, `src/render/`, `src/theme.rs`, `src/scrollbar.rs`), the
appearance settings in `crates/markview/src/appearance.rs`, and the
`crates/zatex` crate are copied or adapted from
https://github.com/rabden/zeron under the MIT License:

```
MIT License

Copyright (c) 2026 Wing

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Spelling and grammar

- `harper-core` 3.0 (https://github.com/automattic/harper), Copyright the
  Harper contributors, under the Apache License 2.0
  (https://www.apache.org/licenses/LICENSE-2.0). Its curated English
  dictionary and rules are compiled into markview. Used unmodified.
- `spellbook` 0.4 (https://github.com/helix-editor/spellbook), under the
  Mozilla Public License 2.0 (https://mozilla.org/MPL/2.0/). Used unmodified;
  its source is available at that address.
- Hunspell dictionaries for languages other than English are not shipped:
  markview reads the ones installed on the system (`/usr/share/hunspell`
  and similar), under their own licenses.

## Fonts

- Geist and Geist Mono (`crates/markview-markdown/assets/fonts/`): SIL Open Font License 1.1, see `Geist-OFL.txt` there.
- Math fonts in `crates/zatex/fonts/`: Fira Math, Euler Math, Libertinus Math and STIX Two Math are under the SIL Open Font License (the `OFL-*.txt` files); New Computer Modern Math and TeX Gyre Pagella Math are under the GUST Font License (`GUST-FONT-LICENSE.txt`).

## Document fonts

The heading, body and code fonts in
`crates/markview-markdown/assets/fonts/reading` are under the SIL Open Font
License 1.1; the list of families, their copyrights and the license text are
in `crates/markview-markdown/assets/fonts/reading/OFL.md`.

Anthropic Serif (the Display cut, in
`crates/markview-markdown/assets/fonts/anthropic`) is the default heading
font. It was supplied by the project owner without a license file and is not
under the SIL Open Font License; confirm its terms before distributing
packages that bundle it.

## Emoji font

`crates/markview-markdown/assets/fonts/emoji/MarkviewEmoji.ttf` is Noto Color
Emoji 2.047 (Copyright 2022 Google Inc., https://github.com/googlefonts/noto-emoji),
under the SIL Open Font License 1.1 (text in the reading fonts' `OFL.md`), with
its family name changed to "Markview Emoji"; see the `README.md` beside it.
