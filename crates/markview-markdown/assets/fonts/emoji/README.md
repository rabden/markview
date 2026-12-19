# Emoji font

`MarkviewEmoji.ttf` is Noto Color Emoji 2.047 (Copyright 2022 Google Inc.,
https://github.com/googlefonts/noto-emoji), the CBDT bitmap build, under the
SIL Open Font License, Version 1.1 (full text in `../reading/OFL.md`). Its
family name is changed to "Markview Emoji" so the app always picks this copy
and never a system emoji font it cannot draw (COLRv1 builds, such as
Fedora's, show as blank space in GPUI). One more change: the letter `m` is
mapped to the font's blank space glyph. GPUI drops a fallback font that has
no `m` (it measures text with that letter), and without this the device's
emoji font would be used instead. Nothing else is modified.
