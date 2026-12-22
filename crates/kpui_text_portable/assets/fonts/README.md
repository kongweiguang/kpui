# Embedded Noto test font subsets

These seven small font subsets are embedded by `kpui_text_portable` for deterministic shaping and raster tests. They originate from the Google Fonts Noto families and are distributed under the **SIL Open Font License 1.1 (OFL-1.1)**. The subsets retain that license; they are test assets, not a general-purpose system font bundle. See the [SIL OFL 1.1 text](https://openfontlicense.org/open-font-license-official-text/) for the license terms.

The constructor verifies every complete file against its SHA-256 digest before the backend is created.

| File | Bytes | SHA-256 |
| --- | ---: | --- |
| `NotoSans-Regular.ttf` | 84,180 | `8832995bde0b33ccc771a40253d2c7c103d7c370f056f158fc166d517aa61f38` |
| `NotoSans-Italic.ttf` | 102,704 | `e7580871453b28f72126a65eab529f1b63244d717deed53ebd5d35c7c1d345cf` |
| `NotoSansSubset-VF.ttf` | 29,424 | `d0369a876479c42b3c5b038b71c779cc4e9f8148dbe4613b23902eba8b1aa7be` |
| `NotoSansArabic-Subset.ttf` | 28,388 | `f0953577b78dc5b445d3dd68ba8f7cb9b08df8c20abf474a08be3d3140abe31a` |
| `NotoSansHebrew-Subset.ttf` | 4,960 | `0800b221dcdd87c00937f15be7b05a7d1f766d4a95781cb9389d37ede2af4df4` |
| `NotoSerifSC-Subset.otf` | 3,488 | `7336f3123770cd0504717c5491c5f76661f1ab48a76e6c0601df29eeb490484e` |
| `NotoColorEmoji-Subset.ttf` | 4,372 | `0d5771b34b219eda562044b7c9a37d52e7b7339420af414fb7a325121a93992b` |
