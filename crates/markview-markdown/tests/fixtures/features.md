# Markdown features

Inline math $e^{i\pi} + 1 = 0$ and $\frac{a}{b}$ sit in the line. An icon
![dot](dot.svg) inside text, a footnote[^note] and another[^2].

Escapes: \*not italic\*, a \| pipe, a \\ backslash. Entities: &copy; 2026,
&rarr; and &amp;. Keys: <kbd>Ctrl</kbd>+<kbd>S</kbd> saves.<!-- hidden note -->

Bare links: https://github.com/rabden/zeron and www.rust-lang.org. Emoji: :rocket: :tada:

1. Install it:

   ```sh
   cargo install markview
   ```

2. Run it.

   It opens the last file.

- [ ] task one
- [x] task two

| Left | Center | Right |
| :--- | :----: | ----: |
| a | b | c |
| longer text | mid | 42 |

```math
\int_0^1 x^2\,dx = \tfrac13
```

[See usage](#usage)

## Usage

Text.

[^note]: The note.
[^2]: Second note.
