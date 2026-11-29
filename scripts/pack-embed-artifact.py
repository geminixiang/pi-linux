#!/usr/bin/env python3
"""Packs an embed artifact directory into a reproducible tar.gz.

Usage: scripts/pack-embed-artifact.py ARTIFACT_DIR OUT.tar.gz PREFIX

Entries are sorted, owned by 0:0 with no names, dated 0, with normalized modes
(0755 for directories, 0644 for files), and gzip carries no name or time, so
the same tree always gives the same bytes.
"""
import gzip
import io
import os
import sys
import tarfile


def main():
    if len(sys.argv) != 4:
        raise SystemExit(__doc__.strip().splitlines()[2])
    root, out, prefix = sys.argv[1:]
    paths = []
    for directory, dirs, files in os.walk(root):
        dirs.sort()
        rel = os.path.relpath(directory, root)
        if rel != ".":
            paths.append(rel)
        paths.extend(os.path.normpath(os.path.join(rel, f)) for f in sorted(files))
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        for rel in sorted(paths):
            full = os.path.join(root, rel)
            info = tarfile.TarInfo(f"{prefix}/{rel}")
            info.mtime = 0
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            if os.path.isdir(full):
                info.type, info.mode = tarfile.DIRTYPE, 0o755
                tar.addfile(info)
            else:
                info.mode, info.size = 0o644, os.path.getsize(full)
                with open(full, "rb") as f:
                    tar.addfile(info, f)
    with open(out, "wb") as f, gzip.GzipFile(filename="", mode="wb", fileobj=f, mtime=0, compresslevel=9) as gz:
        gz.write(data.getvalue())


if __name__ == "__main__":
    main()
