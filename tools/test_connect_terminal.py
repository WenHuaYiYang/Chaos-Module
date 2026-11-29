#!/usr/bin/env python3
"""Run the same PTY engine lifecycle suite with the separate CCN1 backend."""
from pathlib import Path
import subprocess,tempfile
ROOT=Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory(prefix='chaos-ccn-nsh-') as tmp:
    src=(ROOT/'supervisor/tests/web_nsh_harness.rs').read_text(encoding='utf-8')
    # #[path = "..."] 是 Rust 字符串字面量: Windows 绝对路径里的反斜杠会被当成
    # 转义序列(\U \Y ...)直接编译失败。正斜杠在 Windows 上同样有效。
    target=(ROOT/'supervisor/src/connect_nsh.rs').as_posix()
    src=src.replace('../src/web_nsh.rs',target)
    src=src.replace('mod web_nsh;','mod connect_nsh;').replace('crate::web_nsh::chaos_web_terminal_','crate::connect_nsh::chaos_connect_terminal_')
    src=src.replace('b"chaos.web.nsh.worker"','b"chaos.ccn.nsh.worker"')
    p=Path(tmp)/'harness.rs';p.write_text(src, encoding='utf-8');exe=Path(tmp)/'tests'
    subprocess.run(['rustc','--edition=2021','--test',str(p),'-o',str(exe)],check=True)
    subprocess.run([str(exe)],check=True)
