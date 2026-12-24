#!/usr/bin/env python3
"""The hand-over between the stages of build-windows.sh, and the checks that nothing but a
signature changed on the way.

Every stage leaves a folder with a stage.json (path, size and SHA-256 of each file). A file that
went out to be signed may come back with an Authenticode signature and no other change:
  PE      the same bytes, apart from the checksum, the certificate entry and the table at the end
  .ps1    the same bytes, then one signature block (comments only)
  MSI     the same streams, apart from the two signature streams
A folder's own lists prove nothing about who wrote them, so the later stages also take --expect
NAME=SHA256 for every folder, handed over some other way (a job output): of its stage.json, or
for a signed folder of its list of hashes as `sha256sum` prints it, sorted by path.

Subcommands (build-windows.sh calls all of them; --help lists the options):
  check-list   sign-list.txt covers the package: used by every build
  kit          stage build: write <out>/kit and <out>/to-sign
  msi-prepare, msi-finish      stage msi
  setup-prepare, setup-finish  stage setup
  record       stage record: the release's files and windows-build.txt

Standard library only. It never starts another program, so `record` also runs on Linux.
"""
import argparse
import fnmatch
import hashlib
import json
import os
import re
import shutil
import struct
import sys

FORMAT = 1
PE_TYPES = (".exe", ".dll", ".sys", ".ocx", ".cpl", ".scr", ".com", ".efi")
# Everything Windows can check a signature on; a file with a PE or OLE header counts whatever its name
SIGNABLE = PE_TYPES + (".ps1", ".psm1", ".psd1", ".ps1xml", ".vbs", ".vbe", ".js", ".jse", ".wsf",
                       ".msi", ".msp", ".mst", ".cab", ".cat", ".appx", ".msix")
OLE_MAGIC = bytes.fromhex("d0cf11e0a1b11ae1")
MSI_SIGNATURES = ("\x05DigitalSignature", "\x05MsiDigitalSignatureEx")
PS1_BLOCK = re.compile(rb"\r\n# SIG # Begin signature block\r\n(?:# [A-Za-z0-9+/=]+\r\n)+"
                       rb"# SIG # End signature block\r\n")


def die(message):
    raise SystemExit(f"windows-stage.py: error: {message}")


def read(path):
    with open(path, "rb") as f:
        return f.read()


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def write_text(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


# ------------------------------------------------------------------ signatures

def pe_parts(data, name):
    """(offset of the checksum, offset of the certificate entry, table offset, table size)"""
    try:
        pe = struct.unpack_from("<I", data, 0x3C)[0]
        if data[:2] != b"MZ" or data[pe:pe + 4] != b"PE\0\0":
            die(f"{name} isn't a PE file")
        optional = pe + 24
        magic = struct.unpack_from("<H", data, optional)[0]
        directories = {0x10B: 96, 0x20B: 112}.get(magic)
        if directories is None or struct.unpack_from("<I", data, optional + directories - 4)[0] < 5:
            die(f"{name} is a PE file without a certificate entry")
        entry = optional + directories + 4 * 8
        offset, size = struct.unpack_from("<II", data, entry)
    except struct.error:
        die(f"{name} is a cut-off PE file")
    return optional + 64, entry, offset, size


def pe_content(data, name):
    """(digest of what a signature leaves alone, whether it is signed)"""
    checksum, entry, offset, size = pe_parts(data, name)
    if offset or size:
        if offset % 8 or offset <= entry or offset + size != len(data) or size < 16:
            die(f"{name}: its certificate table isn't the end of the file")
        at = offset
        while at < len(data):
            length, _, kind = struct.unpack_from("<IHH", data, at) if at + 8 <= len(data) else (0, 0, 0)
            if length <= 8 or at + length > len(data) or kind != 2:
                die(f"{name}: a bad certificate table")
            at += (length + 7) & ~7
        body = bytearray(data[:offset])
    else:
        body = bytearray(data) + bytes(-len(data) % 8)
    body[checksum:checksum + 4] = bytes(4)
    body[entry:entry + 8] = bytes(8)
    return sha256(body), bool(size)


def msi_content(data, name):
    """The same for an MSI: every storage and stream of the compound file but the signatures."""
    if data[:8] != OLE_MAGIC:
        die(f"{name} isn't an MSI")
    try:
        entries = cfb_entries(data, name)
    except (struct.error, IndexError):
        die(f"{name} is a damaged MSI")
    digest = hashlib.sha256()
    signed = False
    for path, kind, clsid, state, content in sorted(entries, key=lambda e: e[0]):
        if len(path) == 2 and path[1] in MSI_SIGNATURES and kind == 2:
            signed = signed or path[1] == MSI_SIGNATURES[0]
            continue
        line = [list(path), kind, clsid.hex(), state, len(content), sha256(content)]
        digest.update(json.dumps(line).encode() + b"\n")
    return digest.hexdigest(), signed


def cfb_entries(data, name):
    """[(path, kind, class id, state bits, content)] of a compound file ([MS-CFB])"""
    sector_shift, mini_shift = struct.unpack_from("<HH", data, 30)
    if (sector_shift, mini_shift) not in ((9, 6), (12, 6)):
        die(f"{name}: unknown sector size")
    first_dir, _, cutoff, first_mini, _, first_difat, _ = struct.unpack_from("<IIIIIII", data, 48)
    sector_size = 1 << sector_shift
    limit = len(data) // sector_size + 1

    def sector(n):
        start = (n + 1) * sector_size
        if start >= len(data):
            die(f"{name}: a sector outside the file")
        return data[start:start + sector_size].ljust(sector_size, b"\0")

    numbers = f"<{sector_size // 4}I"
    fat_sectors = [n for n in struct.unpack_from("<109I", data, 76) if n < 0xFFFFFFFA]
    n, seen = first_difat, 0
    while n < 0xFFFFFFFA:
        seen += 1
        if seen > limit:
            die(f"{name}: a loop in the sector table")
        *more, n = struct.unpack(numbers, sector(n))
        fat_sectors += [m for m in more if m < 0xFFFFFFFA]
    fat = []
    for n in fat_sectors:
        fat += struct.unpack(numbers, sector(n))

    def chain(first, table):
        out, n = [], first
        while n < 0xFFFFFFFA:
            out.append(n)
            if len(out) > len(table):
                die(f"{name}: a loop in a stream")
            n = table[n]
        return out

    directory = b"".join(sector(n) for n in chain(first_dir, fat))
    mini_fat = []
    for n in chain(first_mini, fat):
        mini_fat += struct.unpack(numbers, sector(n))

    def entry(i):
        raw = directory[i * 128:i * 128 + 128]
        length = struct.unpack_from("<H", raw, 64)[0]
        left, right, child = struct.unpack_from("<III", raw, 68)
        state, = struct.unpack_from("<I", raw, 96)
        start, = struct.unpack_from("<I", raw, 116)
        size, = struct.unpack_from("<Q", raw, 120)
        if sector_shift == 9:
            size &= 0xFFFFFFFF  # [MS-CFB] 2.6.1: the high half may be junk in version 3
        text = raw[:max(length - 2, 0)].decode("utf-16-le", "surrogatepass")
        return text, raw[66], left, right, child, raw[80:96], state, start, size

    root = entry(0)
    mini_stream = b"".join(sector(n) for n in chain(root[7], fat))[:root[8]]

    def content(start, size):
        if not size:
            return b""
        if size < cutoff:
            out = b"".join(mini_stream[n * 64:n * 64 + 64] for n in chain(start, mini_fat))
        else:
            out = b"".join(sector(n) for n in chain(start, fat))
        if len(out) < size:
            die(f"{name}: a cut-off stream")
        return out[:size]

    entries, visited = [((root[0],), root[1], root[5], root[6], b"")], {0}
    todo = [(root[4], (root[0],))]
    while todo:
        i, parent = todo.pop()
        if i == 0xFFFFFFFF:
            continue
        if i in visited:
            die(f"{name}: a loop in its directory")
        visited.add(i)
        text, kind, left, right, child, clsid, state, start, size = entry(i)
        if kind not in (1, 2):
            die(f"{name}: an unknown directory entry")
        path = parent + (text,)
        todo += [(left, parent), (right, parent)]
        if kind == 1:
            todo.append((child, path))
        entries.append((path, kind, clsid, state, content(start, size) if kind == 2 else b""))
    if len({e[0] for e in entries}) != len(entries):
        die(f"{name}: two entries of one name")
    return entries


def kind_of(path):
    ext = os.path.splitext(path)[1].lower()
    return "pe" if ext in PE_TYPES else ext[1:] if ext in (".ps1", ".msi") else die(f"can't sign a {ext or path}")


def describe(data, name, sign):
    """A stage.json entry. A file to sign must be unsigned, and carries what a signature must keep."""
    entry = {"size": len(data), "sha256": sha256(data)}
    if sign:
        kind = kind_of(name)
        if kind == "ps1":
            content, signed = entry["sha256"], b"# SIG # Begin signature block" in data
        else:
            content, signed = (pe_content if kind == "pe" else msi_content)(data, name)
        if signed:
            die(f"{name} is to be signed but has a signature already: decide in sign-list.txt")
        entry.update(sign=True, content=content)
    return entry


def check_signed(data, entry, name):
    """data is entry's file with a signature added, and nothing else."""
    kind = kind_of(name)
    if kind == "ps1":
        signed = b"# SIG # Begin signature block" in data
        same = sha256(data[:entry["size"]]) == entry["sha256"]
        if signed and same and not PS1_BLOCK.fullmatch(data[entry["size"]:]):
            die(f"{name} has more than a signature block after the script")
    else:
        content, signed = (pe_content if kind == "pe" else msi_content)(data, name)
        same = content == entry["content"]
    if not same:
        die(f"{name} changed other than by signing")
    if not signed:
        die(f"{name} came back without a signature")


# ------------------------------------------------------------------ folders and manifests

def files_in(folder):
    """The files under folder as sorted a/b/c paths; links are refused."""
    out = []
    if not os.path.isdir(folder):
        die(f"no folder {folder}")
    for at, dirs, names in os.walk(folder):
        for n in dirs + names:
            if os.path.islink(os.path.join(at, n)):
                die(f"{os.path.join(at, n)} is a link")
        out += [os.path.relpath(os.path.join(at, n), folder).replace(os.sep, "/") for n in names]
    return sorted(out)


def copy(src, dst):
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    shutil.copyfile(src, dst)


def write_stage(folder, stage, info, signs=(), **more):
    files = {p: describe(read(os.path.join(folder, p)), p, p in signs)
             for p in files_in(folder) if p != "stage.json"}
    manifest = {"format": FORMAT, "stage": stage, "info": info, **more, "files": files}
    write_text(os.path.join(folder, "stage.json"), json.dumps(manifest, indent=1, sort_keys=True) + "\n")


def expect(a, name, got):
    """got is the SHA-256 that --expect has for the folder called name."""
    want = [v for n, _, v in (e.partition("=") for e in a.expect) if n == name]
    if len(want) != 1 or not re.fullmatch("[0-9a-f]{64}", want[0]):
        die(f"--expect {name}=<SHA-256> is needed once")
    if got != want[0]:
        die(f"the folder of {name} isn't the one its job handed over ({got}, expected {want[0]})")


def read_stage(a, folder, stage, previous=None):
    """folder's stage.json, after checking that its files are the listed ones, byte for byte, and
    that what went out to be signed is what this checkout's sign-list.txt says."""
    try:
        raw = read(os.path.join(folder, "stage.json"))
        manifest = json.loads(raw)
    except (OSError, ValueError) as e:
        die(f"{folder} has no readable stage.json ({e})")
    expect(a, "kit" if stage == "build" else stage, sha256(raw))
    if manifest.get("format") != FORMAT or manifest.get("stage") != stage:
        die(f"{folder} isn't the hand-over of stage {stage}")
    if previous is not None and manifest.get("previous") != previous["_sha256"]:
        die(f"{folder} was made from another build")
    names = [p for p in files_in(folder) if p != "stage.json"]
    if names != sorted(manifest["files"]):
        odd = sorted(set(names) ^ set(manifest["files"]))
        die(f"{folder} doesn't hold the files its stage.json lists: {', '.join(odd[:5])}")
    for p in names:
        if sha256(read(os.path.join(folder, p))) != manifest["files"][p]["sha256"]:
            die(f"{folder}/{p} changed since stage {stage}")
    if stage == "build":
        package = {p.removeprefix("staged/"): p for p in names if p.startswith(("staged/", "payload/"))}
        signs = {package[p] for p in check_list({k: os.path.join(folder, p) for k, p in package.items()}, a.sign_list)}
    else:
        signs = {"Pyrovision.msi" if stage == "msi" else "PyrovisionSetup.exe"}
    for p in names:
        if manifest["files"][p] != describe(read(os.path.join(folder, p)), p, p in signs):
            die(f"{folder}/stage.json is wrong about {p}, which {'is' if p in signs else 'is not'} to be signed")
    manifest["_sha256"] = sha256(raw)
    return manifest


def hash_list(hashes):
    """{path: SHA-256} in the form of sha256sum's output"""
    return "".join(f"{hashes[p]}  {p}\n" for p in sorted(hashes))


def read_signed(a, name, folder, manifest):
    """{path: SHA-256} of the signed files in folder: all that were to be signed, and no other."""
    want = sorted(p for p, e in manifest["files"].items() if e.get("sign"))
    got = [p for p in files_in(folder) if p != "SHA256SUMS"]
    if got != want:
        die(f"{folder} doesn't hold the files that went out to be signed: "
            f"{', '.join(sorted(set(got) ^ set(want))[:5])}")
    out = {}
    for p in want:
        data = read(os.path.join(folder, p))
        check_signed(data, manifest["files"][p], p)
        out[p] = sha256(data)
    expect(a, name, sha256(hash_list(out).encode()))
    return out


def write_to_sign(folder, source, paths):
    """The folder a signing job gets: the files and their SHA-256 (sha256sum -c), nothing else."""
    hashes = {}
    for p in paths:
        copy(os.path.join(source, p), os.path.join(folder, p))
        hashes[p] = sha256(read(os.path.join(folder, p)))
    write_text(os.path.join(folder, "SHA256SUMS"), hash_list(hashes))


def new_folder(path):
    if os.path.lexists(path) and (not os.path.isdir(path) or os.listdir(path)):
        die(f"{path} isn't empty")
    os.makedirs(path, exist_ok=True)


# ------------------------------------------------------------------ the sign list

def read_list(path):
    sign, never = [], []
    with open(path, encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            verb, _, value = line.partition(" ")
            value = value.strip()
            if verb not in ("sign", "never") or not value:
                die(f"{path}:{number}: not a sign or never line")
            if verb == "sign" and (value in sign or re.search(r"[*?\[\]\\:]|^/|(^|/)\.\.(/|$)", value)):
                die(f"{path}:{number}: a sign line names one file, once")
            (sign if verb == "sign" else never).append(value)
    return sign, never


def package_files(staged, payload):
    """{path in sign-list.txt's form: file} of what WiX packs"""
    out = {p: os.path.join(staged, p) for p in files_in(staged)}
    for p in files_in(payload):
        out[f"payload/{p}"] = os.path.join(payload, p)
    return out


def check_list(files, list_path):
    """The paths to sign. Fails when the list doesn't decide about a file that can be signed."""
    sign, never = read_list(list_path)
    unknown = []
    for p, file in files.items():
        denied = any(fnmatch.fnmatchcase(p.lower(), n.lower()) for n in never)
        if p in sign:
            if denied:
                die(f"{list_path} has both a sign and a never line for {p}")
            describe(read(file), p, True)
        elif not denied:
            with open(file, "rb") as f:
                head = f.read(8)
            if p.lower().endswith(SIGNABLE) or head[:2] == b"MZ" or head == OLE_MAGIC:
                unknown.append(p)
    if unknown:
        die(f"{list_path} says neither sign nor never for: {', '.join(sorted(unknown))}")
    missing = [p for p in sign if p not in files]
    if missing:
        die(f"the package lacks files {list_path} wants signed: {', '.join(missing)}")
    return sign


# ------------------------------------------------------------------ the stages

def cmd_check_list(a):
    print(f"windows-stage.py: {len(check_list(package_files(a.staged, a.payload), a.sign_list))} files to sign")


def wix_sources(folder, staged):
    """What CPack wrote about the package, without the folder it was staged in"""
    out = {}
    for n in ("directories.wxs", "features.wxs", "files.wxs", "main.wxs"):
        text = read(os.path.join(folder, n)).decode("utf-8")
        for form in {staged, staged.replace("/", "\\")}:
            text = text.replace(form, "STAGED")
        out[n] = text
    return out


def cmd_kit(a):
    kit, to_sign = os.path.join(a.out, "kit"), os.path.join(a.out, "to-sign")
    new_folder(a.out)
    staged = f"{a.cpack}/{a.package_name}"
    package = package_files(staged, a.payload)
    signs = check_list(package, a.sign_list)
    inner = {p: p if p.startswith("payload/") else f"staged/{p}" for p in package}
    for p, file in package.items():
        copy(file, os.path.join(kit, inner[p]))
    if sha256(read(a.uninstall)) != sha256(read(package["application/uninstall.exe"])):
        die("the packed uninstall.exe isn't the built one")
    copy(os.path.join(a.build, "CPackConfig.cmake"), os.path.join(kit, "package/CPackConfig.cmake"))
    copy(os.path.join(a.build, "generated_versioninfo/windows_versioninfo_generated.h"),
         os.path.join(kit, "package/windows_versioninfo_generated.h"))
    copy(a.host_license, os.path.join(kit, "package/LICENSE"))
    copy(a.licences, os.path.join(kit, "package/windows-build-licences.tar"))
    copy(a.record, os.path.join(kit, "package/record.txt"))
    for n, text in wix_sources(a.cpack, staged).items():
        write_text(os.path.join(kit, "package/wix", n), text)
    info = {"source_tree": a.source_tree, "release_tag": a.release_tag, "engine_dir": a.engine_dir,
            "build": a.build, "package_name": a.package_name, "cmake": a.cmake}
    write_stage(kit, "build", info, {inner[p] for p in signs})
    write_to_sign(to_sign, kit, [inner[p] for p in signs])
    print(f"windows-stage.py: {len(package)} files in {kit}, {len(signs)} to sign in {to_sign}")


def same_place(info, a):
    """CPackConfig.cmake names files by their full path, and the tree must be the built one."""
    for key, now in (("engine_dir", a.engine_dir), ("source_tree", a.source_tree), ("cmake", a.cmake)):
        if info[key] != now:
            die(f"stage build had {key} {info[key]}, here it is {now}")


def cmake_quote(text):
    if re.search(r'["$;\\]', text):
        die(f"a path CMake can't take as it is: {text}")
    return f'"{text}"'


def cmd_msi_prepare(a):
    kit = read_stage(a, a.kit, "build")
    info = kit["info"]
    same_place(info, a)
    read_signed(a, "signed", a.signed, kit)
    new_folder(a.work)
    # The service: WiX takes it from the folder this names, moved to ours below
    if f"PayloadRoot={info['build']}/wix_payload/" not in read(
            os.path.join(a.kit, "package/CPackConfig.cmake")).decode("utf-8"):
        die("CPackConfig.cmake doesn't take the service from the build's wix_payload")
    for p, e in kit["files"].items():
        if p.startswith("staged/"):
            copy(os.path.join(a.signed if e.get("sign") else a.kit, p), os.path.join(a.work, p))
        elif p.startswith("payload/"):
            copy(os.path.join(a.signed if e.get("sign") else a.kit, p),
                 os.path.join(a.work, "wix_payload", p[len("payload/"):]))
    # CPack runs this in place of the build folder's install step, once for each component. No
    # stripping: it would cut the signatures off (stage build stripped the files)
    write_text(os.path.join(a.work, "install/cmake_install.cmake"),
               f"set(_from {cmake_quote(a.work + '/staged')})\n"
               'if(IS_DIRECTORY "${_from}/${CMAKE_INSTALL_COMPONENT}")\n'
               '  file(INSTALL DESTINATION "${CMAKE_INSTALL_PREFIX}" TYPE DIRECTORY FILES\n'
               '    "${_from}/${CMAKE_INSTALL_COMPONENT}/")\nendif()\n')
    write_text(os.path.join(a.work, "CPackConfig.cmake"),
               f"include({cmake_quote(a.kit + '/package/CPackConfig.cmake')})\n"
               f"set(CPACK_PACKAGE_DIRECTORY {cmake_quote(a.work + '/cpack_artifacts')})\n"
               f"set(CPACK_INSTALL_CMAKE_PROJECTS \"{a.work}/install;Pyrovision;ALL;/\")\n"
               "set(CPACK_STRIP_FILES OFF)\n"
               "foreach(_flags CPACK_WIX_CANDLE_EXTRA_FLAGS CPACK_WIX_LIGHT_EXTRA_FLAGS)\n"
               f"  string(REPLACE {cmake_quote(info['build'])} {cmake_quote(a.work)} "
               '${_flags} "${${_flags}}")\nendforeach()\n')
    print(f"windows-stage.py: the signed files are the built ones; packing from {a.work}")


def cmd_msi_finish(a):
    kit = read_stage(a, a.kit, "build")
    signed = read_signed(a, "signed", a.signed, kit)
    name = kit["info"]["package_name"]
    cpack = f"{a.work}/cpack_artifacts/_CPack_Packages/win64/WIX"
    packed = {p: sha256(read(os.path.join(cpack, name, p))) for p in files_in(f"{cpack}/{name}")}
    want = {p[len("staged/"):]: signed.get(p, e["sha256"])
            for p, e in kit["files"].items() if p.startswith("staged/")}
    if packed != want:
        odd = sorted(p for p in packed.keys() | want.keys() if packed.get(p) != want.get(p))
        die(f"CPack didn't pack the signed files as they were given: {', '.join(odd[:5])}")
    held = {sha256(read(os.path.join(a.extracted, p))) for p in files_in(a.extracted)}
    lost = sorted(p for p, h in signed.items() if h not in held)
    if lost:
        die(f"the MSI doesn't hold the signed {', '.join(lost[:5])}")
    for n, text in wix_sources(cpack, f"{cpack}/{name}").items():
        if text.encode() != read(os.path.join(a.kit, "package/wix", n)):
            die(f"CPack's {n} differs from stage build's: the MSI would install something else")
    new_folder(a.out)
    msi = os.path.join(a.out, "msi")
    copy(a.msi, os.path.join(msi, "Pyrovision.msi"))
    root = f"{a.work}/cpack_artifacts/_CPack_Packages"
    write_text(os.path.join(msi, "packed.txt"),
               "".join(f"input {sha256(read(os.path.join(root, p)))} _CPack_Packages/{p}\n"
                       for p in files_in(root) if not p.endswith(".log")))
    write_stage(msi, "msi", {"signatures": a.signatures}, {"Pyrovision.msi"},
                previous=kit["_sha256"], signed=signed)
    write_to_sign(os.path.join(a.out, "to-sign"), msi, ["Pyrovision.msi"])
    print(f"windows-stage.py: {msi}/Pyrovision.msi holds the signed files; to sign: {a.out}/to-sign")


def cmd_setup_prepare(a):
    kit = read_stage(a, a.kit, "build")
    same_place(kit["info"], a)
    msi = read_stage(a, a.msi, "msi", kit)
    read_signed(a, "signed-msi", a.signed_msi, msi)
    new_folder(a.work)
    copy(os.path.join(a.kit, "package/windows_versioninfo_generated.h"),
         os.path.join(a.work, "generated_versioninfo/windows_versioninfo_generated.h"))
    print(kit["info"]["release_tag"])


def cmd_setup_finish(a):
    msi = read_stage(a, a.msi, "msi", read_stage(a, a.kit, "build"))
    signed = read_signed(a, "signed-msi", a.signed_msi, msi)
    if read(os.path.join(a.signed_msi, "Pyrovision.msi")) not in read(a.setup):
        die("the setup doesn't hold the signed MSI")
    new_folder(a.out)
    setup = os.path.join(a.out, "setup")
    copy(a.setup, os.path.join(setup, "PyrovisionSetup.exe"))
    write_stage(setup, "setup", {"signatures": a.signatures}, {"PyrovisionSetup.exe"},
                previous=msi["_sha256"], signed=signed)
    write_to_sign(os.path.join(a.out, "to-sign"), setup, ["PyrovisionSetup.exe"])
    print(f"windows-stage.py: {setup}/PyrovisionSetup.exe holds the signed MSI; to sign: {a.out}/to-sign")


def cmd_record(a):
    kit = read_stage(a, a.kit, "build")
    signed = read_signed(a, "signed", a.signed, kit)
    msi = read_stage(a, a.msi, "msi", kit)
    signed_msi = read_signed(a, "signed-msi", a.signed_msi, msi)
    setup = read_stage(a, a.setup, "setup", msi)
    signed_setup = read_signed(a, "signed-setup", a.signed_setup, setup)
    if msi["signed"] != signed or setup["signed"] != signed_msi:
        die("a signed file isn't the one the next stage packed")
    msi_bytes = read(os.path.join(a.signed_msi, "Pyrovision.msi"))
    if msi_bytes not in read(os.path.join(a.signed_setup, "PyrovisionSetup.exe")):
        die("the setup doesn't hold the signed MSI")
    test = "test" in (a.signatures, msi["info"]["signatures"], setup["info"]["signatures"])
    if test and not a.allow_test_certificate:
        die("signed with a test certificate (--allow-test-certificate records it as such)")
    new_folder(a.out)
    copy(os.path.join(a.signed_msi, "Pyrovision.msi"), os.path.join(a.out, "Pyrovision.msi"))
    copy(os.path.join(a.signed_setup, "PyrovisionSetup.exe"), os.path.join(a.out, "PyrovisionSetup.exe"))
    copy(os.path.join(a.signed, "staged/application/uninstall.exe"), os.path.join(a.out, "uninstall.exe"))
    copy(os.path.join(a.kit, "package/windows-build-licences.tar"),
         os.path.join(a.out, "windows-build-licences.tar"))
    # The feed takes `valid` only, whatever the file is called (scripts/release-manifest.py)
    lines = [read(os.path.join(a.kit, "package/record.txt")).decode("utf-8"),
             f"signatures {'test' if test else 'valid'}\n",
             read(os.path.join(a.msi, "packed.txt")).decode("utf-8")]
    # Before and after, so the unsigned build can be compared with one made from the source bundle
    for manifest, after in ((kit, signed), (msi, signed_msi), (setup, signed_setup)):
        lines += [f"signed {manifest['files'][p]['sha256']} {after[p]} {p}\n" for p in sorted(after)]
    lines += [f"output {sha256(read(os.path.join(a.out, n)))} {n}\n"
              for n in ("Pyrovision.msi", "PyrovisionSetup.exe", "uninstall.exe", "windows-build-licences.tar")]
    # The release tools read windows-build.txt only, so a test build can't pass for a release
    name = "windows-build-test.txt" if test else "windows-build.txt"
    write_text(os.path.join(a.out, name), "".join(lines))
    print(f"windows-stage.py: wrote {a.out}/{name}")


def main():
    top = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    subs = top.add_subparsers(required=True)

    def sub(name, run, *options):
        p = subs.add_parser(name, allow_abbrev=False)
        for o in options:
            p.add_argument(f"--{o}", required=True)
        p.set_defaults(run=run)
        return p

    where = ("engine-dir", "source-tree", "cmake")
    sub("check-list", cmd_check_list, "staged", "payload", "sign-list")
    sub("kit", cmd_kit, "cpack", "package-name", "payload", "sign-list", "build", "uninstall",
        "host-license", "licences", "record", "release-tag", "out", *where)

    def later(name, run, *options, signatures=True):
        p = sub(name, run, "kit", "sign-list", *options)
        p.add_argument("--expect", action="append", default=[], metavar="NAME=SHA256")
        if signatures:
            p.add_argument("--signatures", choices=("valid", "test"), required=True)
        return p

    later("msi-prepare", cmd_msi_prepare, "signed", "work", *where, signatures=False)
    later("msi-finish", cmd_msi_finish, "signed", "work", "msi", "extracted", "out")
    later("setup-prepare", cmd_setup_prepare, "msi", "signed-msi", "work", *where, signatures=False)
    later("setup-finish", cmd_setup_finish, "msi", "signed-msi", "setup", "out")
    p = later("record", cmd_record, "signed", "msi", "signed-msi", "setup", "signed-setup", "out")
    p.add_argument("--allow-test-certificate", action="store_true")
    a = top.parse_args()
    a.run(a)


if __name__ == "__main__":
    sys.exit(main())
