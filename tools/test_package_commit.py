#!/usr/bin/env python3
"""Verify the plugin COMMIT entry-file check in chaos_package.inc.

为什么单独写这个 harness：
  tools/test_connect_packages.py 已经覆盖了 kind=1/2 的完整投递流程，但它
  链接的是 chaos_files.c，而后者依赖 unistd.h/-fPIC，在 Windows 上只能跳过。
  插件包（kind=3）的 COMMIT 校验曾经因为只认 .cxb 而拒掉所有原生插件
  （入口是 .ko），手机端表现为 CcException(op:0x65, BAD)，而 0x60..0x64 全过。

  这里把校验逻辑从 chaos_package.inc 里原样抽出来编译，只补它用到的
  ccf_strcmp / cc_io_* 桩，不碰 POSIX，因此在任何平台都能跑。
"""
from __future__ import annotations

import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "supervisor/bridge/chaos_package.inc"


def extract_check(text: str) -> str:
    """把 `if(pack_kind==3){ ... }` 那段 COMMIT 校验原样抽出来。

    以注释里的固定标记定位，避免误抓 0x62 里同名的那段。抽取失败直接报错，
    不静默退化成"测试通过"。
    """
    start = text.index("if(pack_kind==3){", text.index("if(op==0x65){"))
    depth = 0
    for i in range(start, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[start:i + 1]
    raise SystemExit("无法从 chaos_package.inc 抽出 COMMIT 校验块")


def rewrite_for_host(block: str, *, allow_no_goto: bool = False) -> str:
    """把生产代码里的 `goto fail` 改写成 `return 0`。

    生产实现靠 goto 跳到一个统一的错误出口（那里还要清理 staging、回状态码）。
    harness 只关心"这段校验判定为通过还是拒绝"，所以每个 goto fail 直接
    返回 0（拒绝）即可；不改判定条件本身，逐字节保留。

    [allow_no_goto] 用于本身就没有 goto 的分支（比如 ccp_resource_ok 用 ok=
    赋值而不是跳转）。这时不做替换，但要求块里确实有 ok= 之类的赋值，
    避免"抽到空块也算通过"。
    """
    if "goto fail" in block:
        return block.replace("goto fail;", "return 0;")
    if not allow_no_goto:
        raise SystemExit("抽出的块里没有 goto fail，结构可能变了，请重新核对")
    if "ok=" not in block and "ok =" not in block:
        raise SystemExit(f"抽出的块既没有 goto fail 也没有 ok= 赋值:\n{block[:300]}")
    return block


def extract_resource_ok(text: str) -> str:
    """抽出 0x64 阶段（每个文件写完时）的 ccp_resource_ok 里 kind==3 的分支。

    这段决定"这个文件的内容像不像它声称的东西"：.cxb 要有 CXB1 头，.ko 要是
    ELF 可重定位文件。放行了假的 .ko，开机 insmod 才失败，用户只会看到
    "插件装上了但不工作"。
    """
    marker = "}else if(pack_kind==3){"
    start = text.index(marker, text.index("static int ccp_resource_ok"))
    depth = 0
    for i in range(start, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                block = text[start:i + 1]
                # 抽出来的是 `}else if(pack_kind==3){...}` 整段：
                #   开头的 `}` 属于上一个分支（kind==1 的字体校验），要去掉；
                #   剩下的 `else if` 离开上一个分支就无法单独成立，改成 `if`。
                block = block[1:]
                if not block.startswith("else if(pack_kind==3){"):
                    raise SystemExit(f"ccp_resource_ok 的 kind==3 分支形状变了:\n{block[:200]}")
                return "if(pack_kind==3){" + block[len("else if(pack_kind==3){"):]
    raise SystemExit("无法抽出 ccp_resource_ok 的 kind==3 分支")


def main() -> int:
    text = SOURCE.read_text(encoding="utf-8")
    block = rewrite_for_host(extract_check(text))
    resource = rewrite_for_host(extract_resource_ok(text), allow_no_goto=True)

    # 抽取结果的自检：必须提到 .ko 和 .cxb，否则说明抓错了块。
    if ".ko" not in block or ".cxb" not in block:
        raise SystemExit(f"抽出的块不含 .ko/.cxb，抓错位置了:\n{block[:400]}")
    if ".ko" not in resource:
        raise SystemExit(f"抽出的 ccp_resource_ok 分支不含 .ko:\n{resource[:400]}")

    harness = f"""
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

/* ---- chaos_package.inc 里这段代码用到的全局量 ---- */
static uint8_t pack_kind = 3;
static uint16_t pack_count = 0;
static char pack_names[256][65];
static char pack_stage[80] = "/stage";
static unsigned error = 0;

/* ---- cc_io 桩：只支持按路径读"文件内容" ---- */
struct fake {{ const char *path; const char *data; }};
static struct fake FAKES[8];
static int FAKE_N = 0;
static void fake(const char *path, const char *data) {{
    FAKES[FAKE_N].path = path; FAKES[FAKE_N].data = data; FAKE_N++;
}}
static int cc_io_open(const char *path, int mode) {{
    (void)mode;
    for (int i = 0; i < FAKE_N; i++) if (!strcmp(FAKES[i].path, path)) return i + 10;
    return -2;
}}
static int32_t cc_io_read(int fd, void *buf, uint32_t size) {{
    const char *d = FAKES[fd - 10].data;
    uint32_t n = (uint32_t)strlen(d);
    if (n > size) n = size;
    memcpy(buf, d, n);
    return (int32_t)n;
}}
static void cc_io_close(int fd) {{ (void)fd; }}
/* 路径拼接：只做 "<base>/<leaf>"，与生产实现同形。 */
static void ccp_path(char *out, const char *base, const char *leaf) {{
    sprintf(out, "%s/%s", base, leaf);
}}
static int ccf_strcmp(const char *a, const char *b) {{ return strcmp(a, b); }}
static unsigned ccf_strlen(const char *s) {{ return (unsigned)strlen(s); }}
#define CCF_ST_BAD 1
/* chaos_io.h 里的打开模式位，harness 只用到只读。 */
#define CC_IO_READ 0

/* 让生产代码里的 goto 目标名有定义（rewrite_for_host 已把 goto fail 改成
   return 0，这里只是防止结构变化时静默通过）。 */
static void reset(void) {{
    pack_count = 0; error = 0; FAKE_N = 0;
    memset(pack_names, 0, sizeof(pack_names));
}}
static void add(const char *name) {{
    strncpy(pack_names[pack_count++], name, 64);
}}
/* 返回 1 = 通过(无错误)，0 = 被拒。 */
static int check(void) {{
    int native = 0;
{block}
    return error == 0;
}}

/* ---- 0x64 阶段：单文件头部校验(ccp_resource_ok 的 kind==3 分支) ----
   入参是"最后写入的文件名"和已读到的头部字节。
   生产里 ok 是 int（ccp_resource_ok 里声明），这里必须同型，否则
   `n>=8 && ...` 这类有符号/无符号混比会触发 -Wsign-compare。 */
static uint8_t RES_H[28];
static int RES_N = 0;
static int res_ok(const char *last_name, const uint8_t *h, int n) {{
    int ok = 0;
    (void)RES_H; (void)RES_N;
    /* 让抽出的代码能引用 pack_names[pack_count-1] 与 h/n。 */
    pack_count = 0;
    strncpy(pack_names[pack_count++], last_name, 64);
    {resource}
    return ok;
}}

int main(void) {{
    /* ===== 0x65 COMMIT: 入口文件是否存在且类型匹配 ===== */
    /* 1. 原生插件: 入口 .ko —— 这正是曾经被误拒的场景。 */
    reset(); add("plugin.cfg"); add("plugin.ko");
    fake("/stage/plugin.cfg", "id=p\\nname=p\\nkind=native\\nentry=plugin.ko\\n");
    assert(check() == 1);

    /* 2. VM 插件: 入口 .cxb。 */
    reset(); add("plugin.cfg"); add("main.cxb");
    fake("/stage/plugin.cfg", "id=p\\nname=p\\nkind=vm\\nentry=main.cxb\\n");
    assert(check() == 1);

    /* 3. 清单缺 kind= 按 vm 处理。 */
    reset(); add("plugin.cfg"); add("main.cxb");
    fake("/stage/plugin.cfg", "id=p\\nname=p\\nentry=main.cxb\\n");
    assert(check() == 1);

    /* 4. 清单说 native 却只有 .cxb -> 拒。 */
    reset(); add("plugin.cfg"); add("main.cxb");
    fake("/stage/plugin.cfg", "id=p\\nname=p\\nkind=native\\nentry=plugin.ko\\n");
    assert(check() == 0);

    /* 5. 清单说 vm 却只有 .ko -> 拒。 */
    reset(); add("plugin.cfg"); add("plugin.ko");
    fake("/stage/plugin.cfg", "id=p\\nname=p\\nkind=vm\\nentry=main.cxb\\n");
    assert(check() == 0);

    /* 6. 没有 plugin.cfg -> 拒。 */
    reset(); add("main.cxb");
    assert(check() == 0);

    /* 7. 原生插件可以带 png/json 素材。 */
    reset(); add("plugin.cfg"); add("plugin.ko"); add("icon.png"); add("meta.json");
    fake("/stage/plugin.cfg", "id=p\\nname=p\\nkind=native\\nentry=plugin.ko\\n");
    assert(check() == 1);

    /* 8. name= 里出现 native 不能误判(只认行首 kind=)。 */
    reset(); add("plugin.cfg"); add("main.cxb");
    fake("/stage/plugin.cfg", "id=p\\nname=native\\nentry=main.cxb\\n");
    assert(check() == 1);

    /* ===== 0x64 END_FILE: 文件头必须像它声称的东西 ===== */
    uint8_t elf[28] = {{0x7f,'E','L','F',1,1,1,0}};
    uint8_t notelf[28] = {{0x7f,'E','L','F',2,1,1,0}};  /* e_type=2 可执行, 不是 ET_REL */
    uint8_t cxb[28] = {{'C','X','B','1'}};
    uint8_t png[28] = {{0x89,'P','N','G'}};

    assert(res_ok("plugin.ko", elf, 28) == 1);
    assert(res_ok("plugin.ko", notelf, 28) == 0);       /* 不是 ELF */
    assert(res_ok("plugin.ko", cxb, 28) == 0);          /* 拿字节码冒充模块 */
    assert(res_ok("plugin.ko", elf, 8) == 0);           /* 太短 */
    assert(res_ok("main.cxb", cxb, 28) == 1);
    assert(res_ok("main.cxb", elf, 28) == 0);           /* 拿模块冒充字节码 */
    assert(res_ok("icon.png", png, 28) == 1);
    assert(res_ok("plugin.cfg", (const uint8_t *)"id=x\\n", 5) == 1); /* 清单不校验头部 */

    printf("PASS plugin COMMIT entry check: native(.ko) / vm(.cxb) / 缺省 vm / 错配拒绝\\n");
    printf("PASS plugin END_FILE header check: .ko 必须是 ELF / .cxb 必须是 CXB1\\n");
    return 0;
}}
"""

    cc = "clang"
    with tempfile.TemporaryDirectory(prefix="chaos-pkg-commit-") as tmp:
        src = Path(tmp) / "commit_check.c"
        src.write_text(harness, encoding="utf-8")
        exe = Path(tmp) / "commit_check"
        subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror",
                        # sprintf/strncpy 在 MSVC 的 UCRT 里被标 deprecated；
                        # harness 自己的桩用它拼路径，关掉这条平台告警即可。
                        "-D_CRT_SECURE_NO_WARNINGS", "-Wno-deprecated-declarations",
                        str(src), "-o", str(exe)], check=True)
        subprocess.run([str(exe)], check=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
