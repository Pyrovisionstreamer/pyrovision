# Windows installer sources

The Windows installer's part of the patched Vibepollo tree, kept as plain files instead of patches.
`engine/patches/0265-windows-installer-sources-from-engine-packaging.patch` applies them;
`overlay.py` writes that patch.

The files are Vibepollo's with our changes, and our own. All are GPL-3.0 except the fonts (`OFL.txt`
beside them) and the texts in `driver_licenses/`. `engine/NOTICE` lists our changes.

| File | What it holds |
|---|---|
| `paths.txt` | which paths are the installer's, as regular expressions |
| `files/` | the installer files that differ from the pinned upstream commit, at their upstream paths |
| `deleted.txt` | upstream installer files that we remove |
| `base.txt` | the mode and blob each of those files has in the pin; `pull` and `make` write it |

An installer file that is in neither `files/` nor `deleted.txt` is upstream's, unchanged.

## Changing the installer

Edit, add or delete files under `files/`, then write the patch again:

```sh
engine/scripts/fetch.sh --commit-only
python3 engine/packaging/windows-installer/overlay.py make
```

To change an upstream file that isn't there yet, copy it from the pinned commit first. To remove an
upstream file, delete it from `files/` and add its path to `deleted.txt`. To drop our change to a file,
or a file of our own, delete it from `files/` and take its line out of `base.txt`.

`make` changes only the 0265 file, and always writes it as a histogram diff. It refuses when another
patch touches an installer path: take that change into `files/` as below. It also refuses when 0265
changes anything else, and when a file is gone from `files/` with none of the steps above.

## Taking a patch's installer changes into `files/`

```sh
engine/scripts/apply.sh
python3 engine/packaging/windows-installer/overlay.py pull engine/work/vibepollo
engine/scripts/fork-branch export --force
python3 engine/packaging/windows-installer/overlay.py rewrite --repo engine/work/vibepollo \
  --pin "$(sed -n 's/^commit=//p' engine/UPSTREAM)" --branch pyrovision/queue-<first 12 of the pin> \
  --out pyrovision/slim --installer --log engine/work/overlay.log
engine/scripts/fork-branch regen --branch pyrovision/slim
engine/scripts/fork-branch roundtrip
```

`rewrite` takes the installer paths out of every patch, drops the patches that held nothing else and
lists them in the log. It stops when `files/` and `deleted.txt` are not what the queue leaves, and
names the patch that last changed each path. The patched tree stays the same.

## Moving to a newer upstream commit

Run `pull` after every move, also when 0265 applied without a conflict. Git applies 0265 when
upstream changed other lines of a file than we did. The patched tree then has both changes, but
`files/` still has only ours, and writing 0265 from it would undo upstream's.

1. Set `commit=` in `engine/UPSTREAM` and bring the queue to the new commit (`engine/README.md`). If
   0265 conflicts, resolve it there like any other patch.
2. With no uncommitted edits in `files/`:

   ```sh
   engine/scripts/apply.sh
   python3 engine/packaging/windows-installer/overlay.py pull engine/work/vibepollo
   python3 engine/packaging/windows-installer/overlay.py make
   ```

3. Read the diff of `files/`: it shows what upstream changed.

Until `pull` has run, `make` refuses and names the files whose upstream version differs from
`base.txt`.
