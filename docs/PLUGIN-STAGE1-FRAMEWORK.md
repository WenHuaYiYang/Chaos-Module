# 阶段 1 报告：插件框架

> 写于 2026-11-28。本报告记录阶段 1 实际落地的内容、设计取舍、以及**尚未验证**的部分。

## 0. 一句话现状

插件框架的**代码全部写完并编译进产物**：VM 系统调用、32 个原生插件槽位、
原生插件 ABI、多模块加载与失败隔离、崩溃隔离、卸载语义。8 个测试套件全过。
**但还没有任何原生插件 `.ko` 被真实加载过** —— 框架就绪，插件本身待做。

## 1. 两类插件（按你的要求）

| | VM 插件 | 原生插件 |
|---|---|---|
| 形态 | `.chx` 字节码 | 独立 `.ko` 模块 |
| 能力 | 受 ISA + 白名单约束 | 完整固件访问 |
| 隔离 | 强（VM 沙箱） | 无（同内核态） |
| 加载 | 宿主读进 arena | 开机脚本 `insmod` |
| 卸载 | 立即生效 | **标记禁用 + 重启生效** |
| 页槽位 | 不占 32 个原生槽 | 占 1 个 |
| 适合 | 设置类小功能（`.bss` 几百字节） | 重功能（应用管理、文件管理……） |

**为什么这样分**：`.ko` 的 `.text` 在 PSRAM 不省内存，把"只占 700 字节"的
设置项做成独立模块是纯亏（省不到 RAM，却多一份模块开销和加载失败面）。
VM 插件零模块开销，正好覆盖这些小功能。

## 2. 落地清单

### 2.1 VM 系统调用（`plugin_syscall.rs`，新增）

VM 原先只能画列表行，做不了"改一个系统设置"。现在加了三条指令：

| 指令 | 语义 |
|---|---|
| `SYS_CALL`(0x80) | operand = 调用号 → 压入返回值 |
| `SYS_SET`(0x81) | 弹栈 value、key → 写系统键 |
| `SYS_GET`(0x82) | 弹栈 key → 压入值 |

**关键设计：VM 永远拿不到固件地址。** 它只能报"调用号/键号"，宿主查白名单
决定放不放行：

```rust
// plugin_syscall.rs
Syscall { id: 0x0102, cap: cap::SETTINGS_WRITE, name: b"rotation_toggle\0",
          run: || unsafe { ... } }
```

- 表项带能力位，插件没被授权就返回 0 且不执行
- 加新功能 = 表里加一行，ISA 不用动
- 卡片预览（`CardHost`）**一律拒绝**所有系统调用 —— 首页重建频率高，
  让它在用户没点任何东西时改设置会产生极难查的竞态

已登记 9 个 syscall + 3 个可写键，覆盖：亮度、屏幕翻转、遮盖熄屏、
日志级别、缓存清理、版本查询、运行时长。

### 2.2 页槽位 8 → 32（`state.rs`）

**先回答"24 是不是固件上限"：不是。** 固件侧没有写死的页数上限：
`register_app(meta, items, count)` 内部是 `alloc (count+2)*4` 动态分配
pages 数组，页号字段是 u16（上限 65535）。所以槽位数纯粹是"预留多少"的取舍。

代价：`.bss` 每槽约 176 B（DESC 116 + PageState + TITLE_TXT 48），
32 槽合计 **+4.2 KB**。实测 `.bss` 1951020 → 1961644（+10.6 KB，
含 KV 区扩到 32 槽和新增模块）。

配套改动：
- `PLUGIN_MAX` 改成 `= state::PLUGIN_PAGE_SLOTS`，两者由编译期断言绑死
- 字节码 arena 96 KiB → 512 KiB（32 槽要跟得上；`install()` 按 32 KiB
  整块预留，所以实际同时常驻 16 个，这是有意的"宁可少装也不做碎片管理"）
- `plugin_page::PAGES` 和槽位名改成**编译期生成**，扩槽不用手写 32 项

### 2.3 插件分页列表页（新增）

32 个插件装不下设置页的 10 个行槽。原退路是"去首页卡片找"，但首页卡片只有
1 个槽且要求 `ui.card` —— 兜不住。所以做真正的分页：

- 设置页：列前 9 个 + 「更多插件…」入口
- 点进去是**内置页** `Pid::PluginList = 62`（`page/plugin_list.rs`），
  一次一屏，底部「下一页」
- 为什么是内置页而不是插件页槽位：它属于宿主，插件卸载后仍要能打开

`PAGE_COUNT` 62 → 63。

### 2.4 原生插件 ABI（`plugin_abi.rs`，新增）

插件与宿主是两个独立模块，**模块之间没有符号链接**（`fetch-module.ko` 的
未定义符号数为 0，固件地址全部静态写死）。所以只能靠约定好的数据形状通信。

```text
/dev/chaos_plugin_00 … _31
  读 192 字节 → PluginStatus   （插件报告状态）
  写 16 字节  → PluginCommand  （宿主下发命令）
```

用 `/dev` 而不是共享内存：`chaos_sup` ↔ `fetch-module` ↔ `capatch`
三个模块现在就是这么通信的，是这套固件上唯一验证过的跨模块通道。

`PluginStatus`（192 B）字段：magic / abi / slot / state / pages / fault /
version[32] / fw_hash[32] / reserved[104]。有编译期断言绑死大小。

`PluginCommand`（16 B）：magic / cmd / arg0 / arg1。
命令：`PING` / `BIND_PAGE` / `REFRESH` / `DISABLE` / `REPORT`。

**页面归属**：插件不自己注册页面。描述符在开机时由宿主一次性交给
`register_app`，插件只能"认领"一个已预留的槽位 —— 因为 `register_app`
是一次性的，补注册会和 notify 链抢状态（交接文档记过的真实故障）。

### 2.5 失败隔离（你明确要求的）

体现在三处：

**① 开机脚本逐个 `insmod`，失败继续下一个**

```sh
PLUGSTATE=/data/chaos/plugins.state
: > $PLUGSTATE
for slot in 0..31:
  if [ -f <ko> ]; then
    if insmod <ko> > <log> 2>&1; then
      echo pNN=ok   >> $PLUGSTATE
    else
      echo pNN=fail >> $PLUGSTATE
    fi
  fi
```

- 用 `if ...; then` 而不是 `&&` 链（后者一个失败会拖垮全部）
- 每个插件独立日志 `insmod.log`
- 结果汇总到 `plugins.state`

**② 宿主逐个探测，探不到就当没装**

`plugin_native::probe()` 每 40 拍（约 2 秒）扫一轮，某个槽探不到只影响它自己。

**③ 崩溃隔离**

`plugin_host::fault()` 累计故障次数，到 3 次自动禁用：
- 置 `AUTO_DISABLED`
- 渲染时直接显示"插件多次出错，已自动停用"，不再跑 VM
- 原生插件还会收到 `DISABLE` 命令让它停掉回调

**为什么需要握手而不只看 `insmod` 返回值**：`insmod` 返回 0 只代表模块被内核
接受，不代表插件可用（可能因固件指纹不匹配、槽位被占而在 ctor 里提前返回）。
真正的存活判据是读状态块确认 `state == READY` 且 `abi`/`fw_hash` 匹配。

### 2.6 卸载语义（你确认的：rmmod 不行）

原生插件不能真正卸载 —— `rmmod` 会让 app 注册链表条目悬空，切表盘时崩。

所以：
- 卸载 = 下发 `DISABLE` + 置 `USER_DISABLED`，模块仍留在内核
- 下次开机脚本发现目录不在了就不会再 `insmod`
- **手机端能读到"待重启"数量**：`PLUGIN_COUNT` 命令把
  `ready_count` 和 `pending_reboot_count` 写进状态块槽位区第 0/1 格

不提示用户"重启后生效"就是骗人，所以这个数必须暴露。

## 3. 产物指标

```
.text      434,270 B
.rodata  1,113,000 B
.data       15,294 B
.bss     1,962,156 B
─────────────────────
静态合计 3,543,896 B
```

相比阶段 1 之前（`.bss` 1,951,020 / `.text` 432,034）：
- `.bss` **+11,136 B**（32 槽 + 新模块的静态量）
- `.text` **+2,236 B**（syscall 分发 + 原生插件管理 + 分页页）

## 4. 测试

`tools/test_plugin.py` 通过，新增第 13 组断言（15 条）：

```
ok  安装器有开机脚本生成函数
ok  开机脚本里有 insmod
ok  每个插件独立判断 insmod 成败（失败不影响后续）
ok  成功/失败分别记录到状态文件
ok  每个插件有独立日志，失败原因可查
ok  结果汇总到 plugins.state 供主模块读取
ok  没有把多个 insmod 串成 && 链（那会让一个失败拖垮全部）
ok  PluginStatus 是 192 字节
ok  PluginCommand 是 16 字节
ok  ABI 带版本号，不匹配可拒绝加载
ok  状态块带固件指纹，装错版本可拒绝
ok  有 probe 探测函数（insmod 成功 != 插件可用）
ok  只有 READY 状态才算就绪
ok  有崩溃隔离入口
ok  崩溃后自动禁用（重启才清）
```

全量套件：`test_plugin` / `test_build` / `test_installer` /
`test_firmware_symbols` / `test_dynamic_icon` / `test_honeycomb` /
`test_floating_ball` / `test_gyro_pointer` 全部 exit 0。

## 5. 尚未验证（必须真机确认）

| 项 | 为什么没验证 | 影响 |
|---|---|---|
| 32 槽位固件是否接受 | 需要真机 `register_app(count=95)` | 逆向代码没看到上限，但没实测过这么大 |
| 原生插件 `.ko` 能否注册 `/dev` 节点 | 还没有插件样本 | 框架对了，但没跑通过一次 |
| `insmod` 失败隔离的实际行为 | 需要故意做一个坏插件 | 脚本逻辑已就位，没实测 |
| 分页列表页的观感 | 需要真机看 | 行距、滚动、翻页手感未验证 |
| VM syscall 的实际效果 | 需要 `.chx` 测试包 | 白名单逻辑对，但没跑过 |

## 6. 下一步（阶段 2）

按收益排序，**先做 P0**（阶段 0 审计发现的大头）：

| 优先级 | 功能 | 可省 RAM |
|---|---|---:|
| P0 | Super Launcher | 558,528 B |
| P0 | 灵动点像素 | 302,161 B |
| P0 | 毛玻璃缓冲 | 198,367 B |
| P0 | 控制中心图集 | 161,280 B |

但**在动手拆之前，必须先做一个最小的原生插件样本**把框架跑通 ——
否则拆了 10 个模块才发现 ABI 有问题，返工量太大。

建议顺序：
1. 做一个 `hello world` 原生插件 `.ko`，验证 `/dev` 节点 + 握手 + 认领页槽
2. 跑通后拆 P0 的第一项（Super Launcher，收益最大且默认关闭）
3. 再逐个拆其余
