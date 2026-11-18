#!/usr/bin/env python3
"""Tar-to-manifest for the pinned, read-only step 2a filesystem."""
import argparse
import hashlib
import json
import tarfile

parser = argparse.ArgumentParser()
parser.add_argument('--hostfs', action='store_true', help='project host uid/gid as guest root')
parser.add_argument('archive')
args = parser.parse_args()
rows = {}
with tarfile.open(args.archive) as archive:
    for member in archive:
        name = member.name.removeprefix('./')
        if name in rows:
            raise SystemExit(f'duplicate path in manifest: {name!r}')
        owner = (0, 0) if args.hostfs else (member.uid, member.gid)
        content = hashlib.sha256(archive.extractfile(member).read()).hexdigest() if member.isfile() else None
        rows[name] = [member.type.decode(), member.mode, *owner, member.linkname, content]
for name, row in sorted(rows.items()):
    print(json.dumps([name, *row], ensure_ascii=True, separators=(',', ':')))
