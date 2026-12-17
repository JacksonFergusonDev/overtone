# Fonts

| File                                                   | Source                                                                                                                         | License                   |
| ------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------ | ------------------------- |
| `dm-sans-latin-*-normal.woff2`                         | [DM Sans](https://github.com/googlefonts/dm-fonts), Latin subset from [Fontsource](https://fontsource.org/fonts/dm-sans) 5.3.0 | SIL Open Font License 1.1 |
| `jetbrains-mono-400.woff2`, `jetbrains-mono-700.woff2` | [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) 2.304, `JetBrainsMono-Regular.ttf` and `JetBrainsMono-Bold.ttf`   | SIL Open Font License 1.1 |

JetBrains Mono is the monospace face in every theme. Fontsource's Latin subset leaves out the arrows, key symbols, and shapes Overtone shows in monospace text (← → ↑ ↓ ↔ in shortcuts and Quick Double, ⌘ ⌥ ⇧ in key caps, ▲ ▼ in sort headers), so those fell back to another font. These files keep Fontsource's Latin ranges and add the Arrows, Miscellaneous Technical, and Geometric Shapes blocks, a few math signs, ♭ ♮ ♯, and ✓ ✗. The upstream font has no ↵, ♪, or ❚, so don't use them in monospace text.

Rebuild a file from the upstream TTF (SHA-256 `a0bf60ef…898d138f` for Regular, `5590990c…2479dcb` for Bold) with:

```bash
uv run --with fonttools --with brotli pyftsubset JetBrainsMono-Regular.ttf --unicodes="U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2190-21FF,U+2212,U+2215,U+2248,U+2260,U+2264-2265,U+2300-23FF,U+25A0-25FF,U+266D-266F,U+2713-2717,U+FEFF,U+FFFD" --flavor=woff2 --layout-features='*' --no-hinting --output-file=jetbrains-mono-400.woff2
```

Hinting is dropped because macOS, iOS, and Android ignore it, which keeps each file near 30 KB.
