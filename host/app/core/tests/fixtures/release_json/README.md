# release.json fixtures (design `release-json.md` section 9)

`drop.json` and `public.json` are the section 1.3 and 1.4 examples as real files, in the sign
box's written form (2-space indent, keys in the design's order, final LF). The hashes are
made-up SHA-256/SHA-1 values of the file names; no payload exists. `drop-linux-tv.json` is the
drop without its Windows files. The Rust tests
(`src/release_manifest.rs`, `src/release_client.rs`) derive one variant per vector from these
files in code and sign them with throwaway test keys (`release_sig::testkit`); they are not
written out as one file per vector.
