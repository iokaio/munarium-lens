# SPDX-License-Identifier: Apache-2.0
"""Create a deterministic ZIP from a regular-file-only release directory."""
from pathlib import Path
import sys
import zipfile


def create(source, destination):
    source, destination = Path(source), Path(destination)
    if not source.is_dir() or destination.exists():
        raise ValueError('invalid source or existing destination')
    entries = sorted(source.rglob('*'))
    if not entries or any(item.is_symlink() or not (item.is_file() or item.is_dir()) for item in entries):
        raise ValueError('invalid release package entry')
    with zipfile.ZipFile(destination, 'x', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for item in entries:
            if item.is_dir():
                continue
            info = zipfile.ZipInfo(item.relative_to(source).as_posix(), (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, item.read_bytes(), compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)


if __name__ == '__main__':
    if len(sys.argv) != 3:
        raise SystemExit('usage: release_zip.py SOURCE DESTINATION')
    create(sys.argv[1], sys.argv[2])
