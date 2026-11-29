#!/usr/bin/env python3
"""Production local file controller against the same POSIX adapter used by protocol tests."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
WINDOWS = os.name == 'nt'
SOURCES = [
    ROOT / 'supervisor/tests/chaos_connect_host.c',
    ROOT / 'supervisor/bridge/chaos_connect.c',
    ROOT / 'supervisor/bridge/chaos_files.c',
]


def run(*args, **options):
    subprocess.run([str(arg) for arg in args], check=True, **options)


def main():
    compiler = shutil.which('gcc' if WINDOWS else 'clang')
    if not compiler:
        print('SKIP local file controller: requires MinGW GCC or POSIX clang')
        return
    flags = ['-std=c11', '-D_DEFAULT_SOURCE', '-O2', '-I', ROOT / 'supervisor/bridge']
    with tempfile.TemporaryDirectory(prefix='chaos-local-files-') as tmp:
        work = Path(tmp)
        if WINDOWS:
            run(compiler, *flags, '-shared', '-Wl,--export-all-symbols',
                f'-Wl,--out-implib,{work / "connect.lib"}',
                *SOURCES, '-o', work / 'connect.dll')
            link = ['-L', f'native={work}', '-l', 'dylib=connect']
        else:
            link = []
            for source in SOURCES:
                obj = work / (source.stem + '.o')
                run(compiler, *flags, '-fPIC', '-c', source, '-o', obj)
                link.extend(['-C', f'link-arg={obj}'])
        binary = work / ('controller.exe' if WINDOWS else 'controller')
        run('rustc', '--edition=2021', ROOT / 'supervisor/tests/local_files_harness.rs',
            *link, '-o', binary)
        run(binary, env=dict(os.environ, CHAOS_CONNECT_TEST_ROOT=str(work / 'fs')))
        path_tests = work / ('path-tests.exe' if WINDOWS else 'path-tests')
        run('rustc', '--test', ROOT / 'supervisor/src/file_path.rs', '-o', path_tests)
        run(path_tests)


if __name__ == '__main__':
    main()
