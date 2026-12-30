#!/usr/bin/env python3
"""Package built Winc plugin processes into release ZIP archives and summarize them.

The archive holds the executable at its root. On Unix-like systems the executable
keeps mode 0755 so Winc can run it after extracting the archive.

Usage:
  package.py --key windows-x64 --program PATH --output DIR --repository OWNER/REPO --tag TAG
  package.py --summarize --output DIR --version X.Y.Z --tag TAG --repository OWNER/REPO
"""

from __future__ import annotations

import argparse
import hashlib
import json
import stat
import sys
import zipfile
from pathlib import Path

KEYS = [
    "windows-x64",
    "windows-arm64",
    "linux-x64",
    "linux-arm64",
    "macos-x64",
    "macos-arm64",
]


def archive_name(key: str) -> str:
    return f"mysh-encoding-{key}.zip"


def package(args: argparse.Namespace) -> None:
    program = Path(args.program)
    if not program.is_file():
        sys.exit(f"program not found: {program}")
    output = Path(args.output)
    output.mkdir(parents=True, exist_ok=True)
    archive = output / archive_name(args.key)
    mode = stat.S_IFREG | 0o755
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
        info = zipfile.ZipInfo(program.name, date_time=(1980, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        info.create_system = 3  # Unix, so external_attr is honoured on macOS/Linux.
        info.external_attr = mode << 16
        bundle.writestr(info, program.read_bytes())
    data = archive.read_bytes()
    metadata = {
        "key": args.key,
        "archive": archive.name,
        "sha256": hashlib.sha256(data).hexdigest(),
        "size": len(data),
        "url": f"https://github.com/{args.repository}/releases/download/{args.tag}/{archive.name}",
    }
    (output / f"{args.key}.json").write_text(
        json.dumps(metadata, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(metadata))


def summarize(args: argparse.Namespace) -> None:
    output = Path(args.output)
    binaries = {}
    for key in KEYS:
        metadata_path = output / f"{key}.json"
        if not metadata_path.is_file():
            sys.exit(f"missing archive metadata: {metadata_path}")
        metadata = json.loads(metadata_path.read_text(encoding="utf-8"))
        binaries[key] = {
            "url": metadata["url"],
            "sha256": metadata["sha256"],
            "size": metadata["size"],
        }
    document = {"tag": args.tag, "version": args.version, "binaries": binaries}
    (output / "binaries.json").write_text(
        json.dumps(document, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(document, indent=2))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--key", choices=KEYS)
    parser.add_argument("--program")
    parser.add_argument("--output", required=True)
    parser.add_argument("--repository")
    parser.add_argument("--tag")
    parser.add_argument("--version")
    parser.add_argument("--summarize", action="store_true")
    args = parser.parse_args()
    if args.summarize:
        for field in ("tag", "version", "repository"):
            if not getattr(args, field):
                parser.error(f"--{field} is required with --summarize")
        summarize(args)
        return
    for field in ("key", "program", "repository", "tag"):
        if not getattr(args, field):
            parser.error(f"--{field} is required")
    package(args)


if __name__ == "__main__":
    main()