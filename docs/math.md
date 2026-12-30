# Math in chat answers

## Decision
Draw a LaTeX subset ourselves with Unicode characters in **Cambria Math**, placed by a small box layout in the
markdown renderer. Anything outside the subset is shown as its source in monospace code.

## Options considered
| Option | For | Against |
|---|---|---|
| Show source as code | free, never wrong | answers with math are hard to read; a step back from KaTeX in 0.50 |
| Unicode only, one line (`x²`, `√(a+b)`) | tiny | no stacked fractions, limits or matrices; many letters have no sub/superscript form |
| **Own subset layout + Cambria Math (chosen)** | no new dependency, font ships with Windows, offline PNG testable | not TeX quality; subset only |
| Full OpenType MATH layout (read the `MATH` table, glyph variants and assembly through DirectWrite) | TeX-like spacing and large delimiters | a large glyph-level text engine; not justified for chat |
| Embed a TeX engine (KaTeX needs a browser; Rust ports need their own fonts and renderer) | wide coverage | browser is ruled out; heavy dependency and binary/memory growth |

## Trade-offs of the chosen way
- Constants (axis height, script shift, spacing) are fixed em ratios, not read from the font's `MATH` table.
- Tall brackets, braces and bars are the normal glyph stretched vertically, so very tall ones look thinner and
  curvier than TeX's assembled glyphs. Radicals, fraction bars and accents are drawn as lines.
- A formula is painted as separate runs. It cannot be selected or copied as text, and has no UI Automation name.

## Delimiters
Inline `$…$` and `\(…\)`; block `$$…$$` and `\[…\]`. A single `$` follows Pandoc's rule (no space inside, no letter
or digit after the closing one), so prices and shell variables stay text. Code spans and blocks are never math. A formula cannot contain a blank
line. Unclosed formulas (streaming) stay text until the closing delimiter arrives.

## Supported
- `\frac` `\dfrac` `\tfrac` `\cfrac` `\binom`; `^` `_` primes; `\sqrt` with index
- Greek; common binary operators, relations, arrows, set and logic signs, dots, `\infty` `\partial` `\nabla`
- `\sum` `\prod` `\coprod` `\bigcup` `\bigcap` `\int` `\iint` `\iiint` `\oint`, with `\limits`/`\nolimits`;
  limits go above and below in block formulas
- Function names (`\sin`, `\log`, `\lim`, `\max` …), `\operatorname`, `\text`, `\bmod`, `\pmod`
- `\left … \right`; `matrix` `pmatrix` `bmatrix` `Bmatrix` `vmatrix` `Vmatrix` `smallmatrix` `cases` `aligned`
  `align` `split` `gathered` `equation`
- `\mathrm` `\mathbf` `\mathbb` `\mathcal` `\mathit`; `\hat` `\bar` `\overline` `\vec` `\tilde` `\dot` `\ddot`
  `\underline`; spacing `\, \: \; \quad \qquad`

Not supported (fallback): `\boxed`, `\color`, `\underbrace`, `\overbrace`, `\stackrel`, `\overset`, `\underset`,
`\not`, `array` with column spec, `\tag`, chemistry, macros (`\newcommand`), and any other unknown command.

## Fallback
- Unknown command, unbalanced input, more than 2000 bytes or 24 nesting levels: the source (without delimiters)
  as inline code; a block formula gets its own lines. It wraps like any text.
- Wider than the column: shrunk down to 70 %, below that shown as code. No horizontal scrolling.

## Where it lives
`echo-core/src/math` (delimiter scan, parser, 20-formula fixture), `echo-ui/src/markdown/math.rs` (layout),
`echo-gfx/src/math_text.rs` (baseline-positioned glyphs with ink metrics).
Preview: `echo-aide --render math out.png [light] [scale=1.5]`.
