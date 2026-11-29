#!/bin/sh
# 构建 supervisor 内核模块 -> supervisor/chaos_sup.ko
#
# 用法: sh tools/build_ko.sh [模块目录] [输出 .ko]
#   默认模块目录 = <仓库根>/supervisor, 默认输出 = <模块目录>/chaos_sup.ko
#
# 前置: nightly 工具链 + rust-src 组件(build-std 要现编 core / compiler_builtins)。
#
# 三个 flag 各在救一个坑:
#   * --target thumbv8m.main-none-eabi 与 -C target-feature=-fpregs —— 软浮点, 与固件自带
#     模块的 e_flags / .ARM.attributes 一致; 硬浮点编出来的加载器不认。
#   * -Z build-std=core,compiler_builtins —— 目标平台上没有现成的 std, 只能现编。
#   * --gc-sections 与 -T merge_sections.ld —— 不 GC 会把 core 的整个 .text 拖进来
#     (历史构建约 550KB); 256KB 是旧 Canopus 安装器阈值，非已证实的 insmod 上限。
#     不 merge 则 .text 大小为 0, 加载器会
#     一声不吭地"装成功", 而模块里一条指令都没有。
#
# 链完还要 fix_ko_layout.py 把各节 sh_addr 从全 0 重排成连续布局(rust-lld -r 不会自己排),
# 最后 verify_chaos_ko.py 要求未定义符号为 0 —— 这个模块没有解析外部符号的阶段,
# 留一个就是运行时跳飞。
set -e

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
src=$(cd "${1:-$root/supervisor}" && pwd)

out=${2:-"$src/chaos_sup.ko"}
# 绝对路径两种形式都认: MSYS 的 /c/... 与 Windows 的 C:/...
# (build.py 从 Windows 调用时传的就是后者, 只认 /* 会误拼出 pwd+C:/... 的双前缀)
case $out in
  /*|[A-Za-z]:[\\/]*) ;;
  *) out="$(pwd)/$out" ;;
esac

cd "$src"
CHAOS_FIRMWARE=${CHAOS_FIRMWARE:-10p-3.101.043}
export CHAOS_FIRMWARE
# CARGO_TARGET_DIR 必须是 Windows 路径: 在 MSYS 下 cargo 是原生 Windows 程序,
# 它不认识 /c/... 这种写法, 会把它当成"当前盘符下的 c 目录", 于是产物全部落到
# C:/c/Users/... 这种镜像路径里。而脚本后面按 $src/target/... 去找 .a 就永远
# 找不到 —— 表现是 cargo 报告 Finished、.ko 却一直是几个月前的旧文件。
# 用 cygpath -m 转成 C:/Users/... 形式(正斜杠, cargo 与 clang 都认)。
target_root="${CARGO_TARGET_DIR:-$src/target}"
case $target_root in
  [A-Za-z]:[\\/]*) ;;
  *) command -v cygpath >/dev/null 2>&1 && target_root=$(cygpath -m "$target_root") ;;
esac
export CARGO_TARGET_DIR="$target_root/$CHAOS_FIRMWARE"
obj_dir="$CARGO_TARGET_DIR/thumbv8m.main-none-eabi/release"
python3 "$here/firmware_symbols.py" --repo "$root" prepare --target "$CHAOS_FIRMWARE" --out "$obj_dir/firmware"
export CHAOS_SYMBOL_DIR="$obj_dir/firmware"
python3 "$here/pack_embedded_assets.py" "$root"

# 关于页的“编译时间”：以前没人设这个变量，option_env! 拿不到就显示 unknown。
# 这里给本地构建兜底；CI 会显式传同一个变量，保证发布产物时间可追溯。
if [ -z "${CHAOS_BUILD_TIME:-}" ]; then
  CHAOS_BUILD_TIME=$(TZ=Asia/Shanghai date "+%Y-%m-%d %H:%M" 2>/dev/null || true)
  [ -n "$CHAOS_BUILD_TIME" ] || CHAOS_BUILD_TIME=unknown
  export CHAOS_BUILD_TIME
fi

RUSTFLAGS="-C target-cpu=cortex-m33 -C target-feature=-fpregs" \
  cargo +nightly build --release --target thumbv8m.main-none-eabi \
    -Z build-std=core,compiler_builtins

# 不能从旧输出目录随意取第一个.a，否则会混入其他模块/旧版本。
lib="$obj_dir/libchaos_sup.a"
[ -s "$lib" ] || { echo "error: missing $lib" >&2; exit 1; }
host=$(rustc +nightly -vV | sed -n 's/^host: //p')
lld="$(rustc +nightly --print sysroot)/lib/rustlib/$host/bin/rust-lld"
echo "rust-lld: $lld"

# Corona's p67 blur is intentionally kept as a verbatim freestanding C
# provider.  Compile it for the same soft-float ABI as Rust before the final
# relocatable link; the provider has no libc/runtime imports and all firmware
# calls are encoded as audited .043 AP addresses in corona_blur.c.
cc=${CC:-clang}
if ! command -v "$cc" >/dev/null 2>&1; then
  # Local fallback: the workspace's xpack GCC. CI still uses clang.
  for cand in arm-none-eabi-gcc "$here/../../../toolchain/xpack-arm-none-eabi-gcc-15.2.1-1.1/bin/arm-none-eabi-gcc"; do
    if command -v "$cand" >/dev/null 2>&1; then cc="$cand"; break; fi
  done
fi
command -v "$cc" >/dev/null 2>&1 || {
  echo "error: clang (or CC) is required to build the C providers" >&2
  exit 1
}
case "$cc" in
  *gcc) cflags_target="-mcpu=cortex-m33 -mthumb -mfloat-abi=soft" ;;
  *)    cflags_target="--target=thumbv8m.main-none-eabi -mcpu=cortex-m33 -mthumb -mfloat-abi=soft" ;;
esac
corona_obj="$obj_dir/chaos_corona_blur.o"
"$cc" $cflags_target \
       -ffreestanding -fno-builtin -fno-stack-protector \
       -DCHAOS_CORONA_PLUGIN_MEMORY \
       -fno-unwind-tables -fno-asynchronous-unwind-tables \
       -ffunction-sections -fdata-sections -O2 \
       -I"$src" -I"$src/corona_vendor/include" -include "$CHAOS_SYMBOL_DIR/firmware.h" \
       -c "$src/corona_blur.c" -o "$corona_obj"

# Network features are part of the Rust UI; their C implementation is required.
python3 "$here/build_network.py" --source "$src/network"

# ChaosConnect private file protocol and audited p67 encrypted L2 carrier.
# rust-lld 是 Windows 原生程序: 不认 MSYS 的 /c/ 形式路径, 也拆不动带空格的
# 命令行参数 —— 全部输入统一经 cygpath 转 C:/ 形式, bridge 四个 .o 与 network
# 的 37 个 .o 一样走响应文件(每行一个带引号路径)。
win() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; return; fi
  # MinGit ships sh without cygpath. Native rust-lld does not translate paths
  # inside response files, so handle its /e/... drive form explicitly.
  case "$1" in
    /[A-Za-z]/*) p=${1#/}; drive=${p%%/*}; printf '%s:/%s' "$drive" "${p#*/}" ;;
    *) printf '%s' "$1" ;;
  esac
}
bridge_rsp="$obj_dir/bridge_objs.rsp"
: > "$bridge_rsp"
for f in chaos_connect chaos_files chaos_io bridge; do
  o="$obj_dir/chaos_bridge_$f.o"
  "$cc" $cflags_target \
         -ffreestanding -fno-builtin -fno-stack-protector \
         -fno-unwind-tables -fno-asynchronous-unwind-tables \
         -ffunction-sections -fdata-sections -O2 \
         -I"$src/bridge" -include "$CHAOS_SYMBOL_DIR/firmware.h" -c "$src/bridge/$f.c" -o "$o"
  printf '"%s"\n' "$(win "$o")" >> "$bridge_rsp"
done

# Network PAN: 四条 --wrap 缺一不可。
#   bnep_register_frame_callback / bnep_init  把 BNEP 帧接进模块私有 netif
#   bt_probe_connect_device                   扫描列表点选: 记下对端 MAC
#   bt_probe_connect_address                  "记住的对端直连": 同样要记 MAC
# 最后这条 2026-11-19 补上: pan_radio.c 里一直有 __wrap_bt_probe_connect_address,
# 但这里没给 --wrap, 链接器不会改写调用点, 包装函数被 --gc-sections 整段丢掉;
# 表现是走"记住的对端"时 pan_radio_addresses() 恒为 0, link 条件永不成立,
# 状态一直停在"正在获取IP"。
"$lld" -flavor gnu -r --gc-sections -u module_main -u chaos_ctor \
       -u chaos_firmware_target \
       -u chaos_bridge_start -u chaos_bridge_stop \
       -u chaos_corona_backgrounds_commit -u chaos_corona_backgrounds_poll \
       -u chaos_corona_backgrounds_pending -u chaos_corona_backgrounds_idle \
       --wrap=bnep_register_frame_callback --wrap=bnep_init --wrap=bt_probe_connect_device \
       --wrap=bt_probe_connect_address \
       -T "$(win "$here/merge_sections.ld")" -o "$(win "$out")" "$(win "$lib")" "$(win "$corona_obj")" \
       "@$(win "$bridge_rsp")" "@$(win "$src/network/build/$CHAOS_FIRMWARE/objects.rsp")"

# 本机可能没有 python3: 有就用原脚本, 没有就用同逻辑的 node 移植。
if command -v python3 >/dev/null 2>&1; then
  python3 "$here/fix_ko_layout.py" "$out"
else
  node "$here/fix_ko_layout.js" "$out"
fi

# 体积瘦身(S1): 局部符号名置空。加载器做重定位只认 symtab 下标, 不需要局部符号名;
# 本模块未定义符号为 0, 保留名字的只有全局/弱符号导出。省 ~56KB, 见 docs/22。
# 需要保留完整符号名调试时: CHAOS_NO_SLIM=1 sh tools/build_ko.sh
if [ "${CHAOS_NO_SLIM:-0}" != "1" ]; then
  node "$here/ko_slim.js" "$out"
fi

if command -v python3 >/dev/null 2>&1; then
  python3 "$here/verify_chaos_ko.py" "$out"
else
  node "$here/verify_chaos_ko.js" "$out"
fi
echo "OK: $out"
