# juice-vodka

A fork of [VODKA](https://github.com/skuza-oss/vodka) 0.7.6, the Xbox Series compatibility layer, focused on RDNA 2
and CPU patches that help older Intel chips. It is tuned for one PC and tested only there:

- Intel Core i9-9900K
- AMD Radeon RX 6800
- 32 GB DDR4-3200
- the latest CachyOS, RADV, GE-Proton 11-17

The patches below were picked from recent VODKA, LarpCity and freaky-larp work. We tried them alone and together,
and kept the combination that gave the best stability, fps and 0.1% lows. Settings are stock in game, and the
title's original cloud shader is kept. The only changes are the launch settings in [`juice/juice.env`](juice/juice.env).

Everything else (requirements, Linux setup, runtimes) is as in VODKA: see the
[VODKA readme](https://github.com/skuza-oss/vodka/blob/v0.7.6/README.md) and [linux/README.md](linux/README.md).

## Results

Frame generation is off in every run. Each row is one run, so read small differences as noise. Stats come from a
MangoHud frame log:

- **1% / 0.1% low:** the 99th / 99.9th percentile frame time, shown as fps.
- **Variation:** the standard deviation of frame times.
- **Longest:** the single longest frame.

### Opening of the game

A scripted run from the start of the game covers about 170 s: the end of loading, the first cutscene, walking
and a camera turn. It runs at a 60 fps cap. The longest frames are all at the load and cutscene cuts: no frame
over 50 ms while turning or standing.

**Series S preset, 720p rendered to 1080p with FSR 4**

| Build | Avg fps | 1% low | 0.1% low | Variation | Longest |
|---|---|---|---|---|---|
| VODKA 0.7.3 + RDNA 2 and loader patches* | 45.5 | 26.9 | 14.8 | 5.86 ms | 248 ms |
| VODKA 0.7.6 + RDNA 2 and loader patches* (2 runs) | 46.3 | 28.1 | 13.7 | 5.39 ms | 230 ms |
| + 9 open VODKA PRs* | 46.2 | 27.6 | 13.1 | 5.42 ms | 217 ms |
| **juice-vodka** (+ 11 CPU commits)* | **46.7** | **29.0** | **15.1** | **5.26 ms** | 223 ms |

\* These ran with VODKA's cloud shader rewrite, before we switched back to the original shader. The opening is
indoors. On 0.7.6 with the same patches, the original shader measured 47.4 / 29.4 / 14.5 / 5.36 ms / 214 ms, so
the switch costs nothing.

**Series X preset, 1920x1088 rendered to 4K with FSR 4**

| Build | Avg fps | 1% low | 0.1% low | Variation | Longest |
|---|---|---|---|---|---|
| VODKA 0.7.3 + RDNA 2 and loader patches | 33.5 | 20.2 | 10.5 | 6.95 ms | 278 ms |
| VODKA 0.7.6 + RDNA 2 and loader patches | 33.0 | 20.8 | 9.4 | 6.62 ms | 262 ms |
| + 9 open VODKA PRs | 32.7 | 20.9 | 11.1 | 6.30 ms | 253 ms |
| **juice-vodka** (original cloud shader) | **32.4** | **20.8** | **11.0** | **7.04 ms** | 255 ms |

At 4K the RX 6800 is the limit, so the CPU patches barely show.

### City sweep

The sweep is a 176.5 s scripted camera flight through downtown, at a 30 fps lock with the original cloud shader.

| Preset | Upscaler | Avg fps | 1% low | 0.1% low | Variation | Longest |
|---|---|---|---|---|---|---|
| Series S, 720p to 1080p | the game's own TAAU | 29.7 | 21.1 | 16.8 | 3.56 ms | 63.8 ms |
| Series S, 720p to 1080p | FSR 4 | 29.7 | 20.1 | 17.0 | 4.00 ms | 65.1 ms |
| Series X, 1920x1088 to 4K | FSR 4 | 27.8 | 16.9 | 13.3 | 6.02 ms | 77.4 ms |

Series S holds the 30 lock in the city.

### Known issue

About 1 in 12 launches crashes while the opening loads, as on every VODKA build we ran (VODKA #2950 class).
It happened once on this build too, before the city sweep started. A relaunch gets past it.

## Patches

On top of VODKA 0.7.6, in commit order. Picked commits keep their authors.

**RDNA 2 and loader (ported to VODKA by us)**

- **RDNA 2 RADV fixes** (`LARP_BARRIER_PFP_SYNC`, `LARP_RT_COPY_SRV`), from freaky-larp `e0542626` by
  DekompileDisDih. We ported them, turned them on by default (`=0` turns them off) and kept stock VODKA's warm
  shader-cache identity.
- **Console instructions**, from LarpCity 1.4:
  - the native `insertq` thunk (LarpCity #5559 by Noologos, with yaro)
  - the in-place `monitorx`/`mwaitx` patch by aptenstudio
  - VODKA's own `clzero` thunks

  We ported these into VODKA's loader. Both patches are in the build but off in `juice.env`
  (`LARP_PATCH_WAITS=0`, `LARP_PATCH_INSERTQ=0`). They gave the same fps, and they were on in every crash we saw.

**Open VODKA PRs (cache-neutral)**

The performance change of each PR, as it stood when we tested (16 Dec), without the PRs' CI and test-fixture
commits. #3419 and #3431 have changed upstream since.

- [#3450](https://github.com/skuza-oss/vodka/pull/3450) fewer queue scans for large command list batches, by fantastic-candy
- [#3456](https://github.com/skuza-oss/vodka/pull/3456) card copy destinations checked without a temporary list, by hodenbaer
- [#3457](https://github.com/skuza-oss/vodka/pull/3457) bounded in-flight owner map reused in submission planning, by hodenbaer
- [#3461](https://github.com/skuza-oss/vodka/pull/3461) known views filtered before write-watch page intervals, by hodenbaer
- [#3431](https://github.com/skuza-oss/vodka/pull/3431) in-place title reads in a per-thread slot, by KurepaBoss (its first two commits)
- [#3432](https://github.com/skuza-oss/vodka/pull/3432) descriptor record stripes packed into shared lines, by KurepaBoss
- [#3332](https://github.com/skuza-oss/vodka/pull/3332) PromotedStageCache kept across disjoint transient table fills, by SlhwSR
- [#3419](https://github.com/skuza-oss/vodka/pull/3419) descriptor table slots reused across shader binds, by fantastic-candy
- [#3443](https://github.com/skuza-oss/vodka/pull/3443) geometry descriptors reused for BLAS sizing, by fantastic-candy

**CPU commits from older open VODKA PRs (cherry-picked unchanged)**

- [#2727](https://github.com/skuza-oss/vodka/pull/2727) by joaximo:
  - fewer wineserver round trips and idle wakeups
  - less shared-state traffic between list translators
  - opt-in AVX2 CRT memcpy/memmove/memset (`LARP_CRT_MEM=1`, with its test)
  - a timed backstop for idle XMA partitions
  - runtime-only knobs kept out of the cache manifest
  - review fixes
- [#2869](https://github.com/skuza-oss/vodka/pull/2869) AVX2 non-temporal stores in safecopy for transfers of 4 KiB and up, by OrangeCrane1738
- [#2871](https://github.com/skuza-oss/vodka/pull/2871) idle GetAsyncKeyState polling gated with GetLastInputInfo, by OrangeCrane1738
- [#2866](https://github.com/skuza-oss/vodka/pull/2866) AVX2+FMA convolution reverb and FFT butterflies, by OrangeCrane1738
- [#2489](https://github.com/skuza-oss/vodka/pull/2489) fast title memcpy/memmove/memset under Wine, on by default (`LARP_TITLE_COPIES=host` turns it off), by flippy2401 (its first commit)

**City sweep (ported by us)**

- The benchmark routes from VIctory-xmem by lobomfz and contributors (unstable branch).
  Tim-van-Oudheusden wrote the citysweep, streets, tour and spin routes, with goldfishdev, elholandes and Bushyon.
  The idea and the flight are theirs. We trimmed xmem's bench core to what the routes need, stubbed out its mod
  menu and free camera, and hooked the routes in after VODKA's heap events. Nothing changes unless
  `VICTORY_BENCH_ROUTE` is set.

### What we changed ourselves

- The two ports above, and the RDNA 2 fixes on by default.
- The city sweep port: `crates/larp-loader/src/bench_route/` and two lines in `apps/larp/src/run.rs`.
- `juice/`: the launch settings, the two scripts, the original cloud shader (by leaving out
  `0908c3a85098c08c` from the shader pack at launch) and the frame stats tool.

Nothing else of VODKA is changed.

### Tried and left out

- VODKA's cloud rewrite: no measurable gain, so the original shader stays.
- `LARP_THIN_STREAM_YIELD`: no gain.
- The monitorx/insertq patches on: same fps, and the crashes we saw.
- The heap-load guard off (#2684): slower, and 3 crashes in 8 runs.
- `LARP_CRT_MEM=1` on top: it covers the same copies as the default title copies, so it stays opt-in.

## Build

```bash
bash linux/build.sh
```

The dependencies (Rust, cargo-xwin, clang, DXC) are listed in [linux/README.md](linux/README.md).

## Use

1. Create `juice/local.env` (git ignores it):

   ```bash
   JUICE_TITLE="/path/to/title/game"
   # PROTONPATH="/path/to/GE-Proton11-17"   # else VODKA's run.sh finds one
   ```

2. Put the FSR DLLs (`amd_fidelityfx_loader_dx12.dll`, `amd_fidelityfx_upscaler_dx12.dll`) in
   `~/.local/share/juice-vodka/fsr`. Without them, the game's own upscaler is used.
3. Install the shader compiler once: `bash linux/setup.sh --install-compiler`.

Play (default `series-s`):

```bash
juice/play.sh series-s
juice/play.sh series-x
```

The city sweep takes the preset as an argument (MangoHud needed):

```bash
juice/sweep.sh series-s
juice/sweep.sh series-x
```

The sweep starts the game and presses A on the title screen to continue your save. It takes the camera on the
flight (the player is moved and frozen meanwhile), then closes the game and prints avg, 1% and 0.1% lows,
variation and the longest frame. It runs on a copy of your save folder and never touches the real one.
`streets`, `tour` and `spin` can be passed as a second argument but are untested here. The prefix, saves and
caches live in `~/.local/share/juice-vodka` (`JUICE_HOME`), apart from any other VODKA install. The first
launch builds the shader cache, so expect stutter in that first session.

## Credits and license

[VODKA](https://github.com/skuza-oss/vodka) is by skuza and contributors. Its readme credits the projects it
builds on. The patch authors are listed above, and each picked commit keeps its author. juice-vodka is licensed
under GPL-3.0-or-later, like VODKA: see [LICENSE](LICENSE).

## Legal

This repository has no game files, game code, game assets, saves, shader caches, keys or proprietary SDK
binaries, and it never downloads any. To use it you need your own legally obtained copy of the title. It is an
independent compatibility project for running software you own on hardware you own. It is not affiliated with
or endorsed by the title's developer or publisher, or by the VODKA authors. All trademarks belong to their
owners. It is provided as is, without warranty. Do not use it to infringe anyone's rights. If you believe
something here infringes yours, open an issue and it will be looked at promptly.
