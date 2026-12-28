#!/usr/bin/env python3
"""Bundle only project sources and boot artifacts. Never include guest disks."""
import hashlib
from pathlib import Path
import tarfile

files = [Path(name) for name in ('README.md', 'Cargo.toml', 'Cargo.lock',
                                  'Makefile', 'abi.rs', '.gitignore')]
for directory in ('kernel', 'user', 'docs', 'scripts', 'tests'):
    for path in sorted(Path(directory).rglob('*')):
        if path.is_file() and path.suffix in {'.toml', '.rs', '.S', '.ld', '.py', '.md'}:
            files.append(path)
for arch in ('riscv64', 'x86_64', 'aarch64'):
    for name in ('kernel.img', 'kernel.elf', 'init.elf', 'pingpong.elf'):
        files.append(Path('target') / arch / name)

archive = Path('dist/Nexus-0.1.0.tar.gz')
archive.parent.mkdir(exist_ok=True)
with tarfile.open(archive, 'w:gz') as bundle:
    for path in files:
        bundle.add(path, arcname=str(Path('Nexus') / path))
digest = hashlib.sha256(archive.read_bytes()).hexdigest()
Path(str(archive) + '.sha256').write_text(f'{digest}  {archive.name}\n')
print(archive, digest)
