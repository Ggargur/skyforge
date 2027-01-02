# Optimiser

`skyforge-optimise` recompresses uncompressed textures into a cache BSA.
Inputs are never modified: the result is a new archive.

Only textures are handled so far. Mesh optimisation and deduplicated archives
are planned.

## Usage

```sh
cargo run --release -p sky-optimise --bin skyforge-optimise -- \
    --archive "<Skyrim>/Data/Skyrim - Textures0.bsa" \
    --loose "<mod folder>" \
    --out "Skyforge - Optimised.bsa" \
    --report decisions.tsv
```

`--archive` and `--loose` repeat. Later archives override earlier ones, and
loose directories sit above the archives.

## Quality gate

A texture is only replaced when the compressed result is close enough to the
original. Closeness is PSNR, measured per mip.

| Flag | Default | Meaning |
|---|---|---|
| `--bc1-psnr` | 36 dB | Minimum for BC1 results |
| `--bc7-psnr` | 40 dB | Minimum for BC7 results |
| `--data-psnr` | 45 dB | Minimum for non-colour maps (`_n`, `_msn`, `_s`, ..., and any suffix not known to be colour) |
| `--alpha-psnr` | 45 dB | Minimum for the alpha channel alone |
| `--alpha-threshold` | 128 | Alpha-test threshold that cutout textures must not cross |
| `--soft-cutout-band` | 48 | How far from the threshold an alpha still counts as a cutout's soft edge |
| `--soft-cutout-fraction` | 0.01 | Share of such texels that makes a mostly binary alpha a cutout |

A name without a suffix, with a number for one, or with `_d`, `_diffuse`,
`_diff`, `_albedo`, `_col` or `_color` is a colour map. Only those may become
BC1. Any other suffix counts as data.

A texture that fails the gate is left as it is. `--report` writes the
decision for every file.

## Other flags

| Flag | Default | Meaning |
|---|---|---|
| `--out` | `Skyforge - Optimised.bsa` | Output archive |
| `--limit <N>` | none | Only process the first N textures, sorted by path |
| `--bc1-level` | 10 | BC1 quality, 0 to 18 |
| `--bc7-level` | 1 | BC7 effort, 0 (fast) to 6 (slow) |
| `--prefer-bc7` | off | Use BC7 for opaque colour maps instead of trying BC1 first |

## Not done

The cutout detection and the suffix list are not checked against popular
texture mods.
