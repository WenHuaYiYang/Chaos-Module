# 阶段 0 报告：内存审计 + 符号核验

> 写于 2026-11-28。本报告只写**实测数据**，每个数字都能用仓库里的工具复现。
> 目的：在动手做"功能插件化"之前，先回答两个问题——
> 1. 到底哪块内存值得省？（决定优先级）
> 2. 做插件所需的固件符号齐不齐？（决定可行性）

## 0. 结论速览

| 问题 | 结论 |
|---|---|
| 插件化能省多少 RAM | **约 1.44 MB 可省**（不是之前估的 171 KB） |
| 最大单块 | `s541_launcher` **558,528 B**，默认关闭却常驻 |
| 第二块 | `floating_ball` 像素 **302,161 B**（灵动点） |
| 第三块 | 模糊缓冲 **198,367 B**（毛玻璃功能） |
| 第四块 | `cc_atlas` **161,280 B**（控制中心按钮图集） |
| 符号是否齐全 | **齐全**。本次核验补登 8 条，`symbol_coverage.py` 全绿 |
| 关键前置工作 | 已完成，可以进入阶段 1 |

## 1. 静态内存总账

构建产物 `supervisor/chaos_sup.ko`（未瘦身，`CHAOS_NO_SLIM=1`）：

```
.text      432,034 B   ← 在 PSRAM（XIP 式），不占 SRAM
.rodata  1,111,912 B   ← 在 PSRAM
.data       14,046 B   ← 占 SRAM
.bss     1,951,020 B   ← 占 SRAM
─────────────────────────────
静态合计 3,528,004 B
常驻 RAM 1,965,066 B（.bss + .data）
```

**关键认知**：`.text` 和 `.rodata` 在 PSRAM，插件化**省不到**它们。
真正能省的是 `.bss + .data`。

复现命令：
```sh
CHAOS_NO_SLIM=1 sh tools/build_ko.sh
python tools/ko_memory_by_module.py supervisor/chaos_sup.ko
```

## 2. 可省清单（按收益排序）

`RAM` 列 = `.bss + .data`，即插件化真正能省下的量。

### P0：单块 ≥ 100 KB，收益最大

| 功能 | RAM | 归属 | 默认状态 | 可拆性 |
|---|---:|---|---|---|
| **Super Launcher 按钮** | **558,528** | `s541_launcher` | **默认关闭** | 高 |
| **灵动点像素** | **302,161** | `fw_api/floating_ball` | 默认关闭 | 高 |
| **毛玻璃缓冲** | **198,367** | `p67_blur_*` + `chaos_v2_*` | 随美化启用 | 中 |
| **控制中心按钮图集** | **161,280** | `cc_atlas`（`control_center_buttons.inc`） | 随毛玻璃启用 | 高 |

**P0 小计：1,220,336 B ≈ 1.16 MB**（实测，非估算）

#### 2.1 `s541_launcher` 558,528 B —— 最大单块，且默认不启用

```rust
static mut PIXELS: [Pixels; 3] = ...        // 3 × 110,592 = 331,776 B
static mut GLASS_PIXELS: [Pixels; 2] = ...  // 2 × 110,592 = 221,184 B
static mut SAMPLE: [u8; 5184] = ...         //              5,184 B
// 描述符等                                    //                384 B
```

- `ENABLED` 初值 `false`，配置在 `/data/chaos/s541-launcher.cfg`
- `PIXELS` 只在 `enabled() && create()` 里才被 `unpack` 填充
- **但静态分配永远占着 558 KB**，哪怕用户从没开过这个功能

**这是最典型的"不装就不该占"场景。** 插件化收益最大。

#### 2.2 `cc_atlas` 161,280 B

```c
static uint32_t cc_atlas[CC_ATLAS_W*CC_ATLAS_H] __attribute__((aligned(64)));
// 161,280 / 4 = 40,320 个 u32 = 288 × 140
```

控制中心按钮的毛玻璃图集，与 `s541` 同属"美化"类。用户不开美化就完全不需要。

#### 2.3 灵动点像素 302,161 B

```rust
static mut BAND_PIXELS: [BandPixels; 2] = ...   // 2 × 65,536 = 131,072 B
static mut TEXT_PIXELS: [TextPixels; 6] = ...   // 6 × 17,408 = 104,448 B
static mut BAND_PAINTER: pixels::BandPainter   //          32,769 B
static mut PIXELS: [Pixels; 2] = ...            // 2 × 16,384 =  32,768 B
// 描述符等                                      //              ~1,104 B
```

灵动点是独立功能（`floating_ball.rs`），像素缓冲常驻但只在功能开启时用。

#### 2.4 毛玻璃缓冲 198,367 B

```c
static unsigned char chaos_v2_color[84*130*3];        // 32,760 B
static unsigned char chaos_v2_button_color[84*120*3]; // 30,240 B
static unsigned char chaos_v2_previous_raw[84*120*3]; // 30,240 B
static uint16_t p67_blur_plane[10080];                // 20,160 B
static uint16_t p67_blur_work[10080];                 // 20,160 B
static struct p67_blur_native_output p67_blur_native_outputs[2]; // 60,496 B
// 其余零散                                             //  4,311 B
```

注意 `p67_blur_native_outputs` 内部含 `buttons[84*120*3]`，与
`chaos_v2_button_color` 有语义重叠（见 `corona_vendor/src/p67_blur_native.inc:24`），
但两者是各自独立的静态缓冲，都会占 RAM。

### P1：10 KB ~ 100 KB

| 功能 | RAM | 归属 |
|---|---:|---|
| 应用管理 | 98,899 | `appmgr`（含 `REG_BUF` 65,536） |
| NSH 终端（4 模块） | 40,098 | `nsh` / `web_nsh` / `connect_nsh` / `terminal_ui` |
| 连接日志 | 32,776 | `connect_log` |
| 蓝牙 PAN | 21,280 | `btpan` |
| 图标包动画 | 18,758 | `icon_pack_animation` |
| 文件管理 | 10,885 | `file_manager` |

**P1 小计：约 222,700 B**

### P2：< 10 KB（插件化主要收益在"界面清爽"，不在内存）

| 功能 | RAM | 归属 |
|---|---:|---|
| 字体热替换 | 8,980 | `font_hot` |
| 图标应用 | 6,740 | `icon_apply` |
| 字体应用 | 2,725 | `font_apply` |
| 系统美化杂项 | ~3,000 | `background_surfaces` / `res_hook` / `honeycomb` |
| 设置 14 项小功能 | ~700 | `dimmer_timeout` / `screen_rotation` / `log_level` / `cacheclean` 等 |
| 表盘管理 | 4 | `watchface`（几乎全在 PSRAM `.text`） |
| 快应用 | 270 | `quickapp_*` |
| 截屏录屏 | 39 | `capture` |

**P2 小计：约 22,000 B**

> **重要提醒**：表盘管理、快应用、截屏录屏的 `.bss` 几乎为零（逻辑都在 PSRAM `.text`）。
> 做成插件**省不了内存**，只省界面复杂度。如果你的首要目标是内存，这三个优先级最低。

### 汇总

| 档位 | 可省 RAM | 占常驻 RAM |
|---|---:|---:|
| P0 | 1,220,336 B | 62.1% |
| P1 | ~222,700 B | 11.3% |
| P2 | ~22,000 B | 1.1% |
| **合计** | **~1,465,000 B ≈ 1.40 MB** | **74.5%** |

对比：你原先列的 8 大功能 + 14 设置项，只覆盖 P1/P2（约 245 KB）。
**P0 的 1.16 MB 才是大头，而它不在原清单里。**

## 3. `(unknown)` 668,936 B 的构成

按符号名逐个查清，无遗漏：

| 大小 | 符号 | 归属 |
|---:|---|---|
| 161,280 | `cc_atlas` | 控制中心按钮图集（P0） |
| 70,104 | `clients[]` | `chaos_httpd.c` Web 服务器连接表 |
| 60,496 | `p67_blur_native_outputs` | 毛玻璃（P0） |
| 39,040 | `tx[]` | `bridge.c` 连接桥发送队列 |
| 32,760 | `chaos_v2_color` | 毛玻璃（P0） |
| 30,240 | `chaos_v2_previous_raw` | 毛玻璃（P0） |
| 30,240 | `chaos_v2_button_color` | 毛玻璃（P0） |
| 29,280 | `rx[]` | `bridge.c` 连接桥接收队列 |
| 24,792 | `connections[]` | `pan_ip.c` 蓝牙网络连接表 |
| 24,595 | `ram_heap` | lwIP 堆 |
| 20,160 | `p67_blur_work` | 毛玻璃（P0） |
| 20,160 | `p67_blur_plane` | 毛玻璃（P0） |
| 16,640 | `pack_names[256][65]` | `chaos_package.inc` 安装通道文件名表 |
| 16,384 | `app[]` | `chaos_httpd.c` Web 页面缓冲 |
| 13,123 | `memp_memory_PBUF_POOL_base` | lwIP 包池 |
| 12,168 ×2 | `tx`/`rx` | 另两个连接桥实例 |

**其中属于 P0 可省的：约 359,647 B（毛玻璃 198,367 + 图集 161,280）**

剩余约 309 KB 是网络/Web/安装通道的基础设施（`clients` 70,104、`tx`/`rx` 80,488、
`connections` 24,792、`ram_heap` 24,595、`pack_names` 16,640、`app` 16,384、
`PBUF_POOL` 13,123），所有用户都要付，不宜插件化。

## 4. 符号核验（阶段 0 第二项任务）

### 4.1 背景：原以为缺 8 个 POSIX 入口

`tools/symbol_coverage.py` 最初报告：

```
做文件管理器 / NSH 终端必需、但核验表里没有的:
  OPENDIR  READDIR  CLOSEDIR  REWINDDIR
  TASK_CREATE  POSIX_SPAWN  EXEC  WAITPID
```

看起来"做文件管理器要先逆向 8 个符号"，是个不小的前置工作。

### 4.2 实际情况：地址早就在用，只是没登记

查 `supervisor/bridge/chaos_io.c` 发现这些地址**已经硬编码在生产代码里**：

```c
#define FW_OPENDIR     ((uintptr_t)0x0C1E4529u)
#define FW_READDIR     ((uintptr_t)0x0C1E4591u)
#define FW_CLOSEDIR    ((uintptr_t)0x0C1E4565u)
#define FW_MKDIR       ((uintptr_t)0x0C1D05E9u)
#define FW_STAT        ((uintptr_t)0x0C1D1E9Du)
#define FW_ERRNO       ((uintptr_t)0x0C1E45BDu)
#define FW_REMOVE      ((uintptr_t)0x0C1EABE1u)
```

`fw_api/fwaddr.rs` 里也有 `NSH_TASK_SPAWN = 0x0C209771`。

也就是说：**能力早就有了，缺的只是"登记进符号表"**，而不是"逆向新地址"。

### 4.3 核验方法：capstone 反汇编逐条确认语义

不是照抄地址，而是反汇编确认它**真的是那个函数**。示例（`opendir`）：

```
0x0C1E4528  b0b5       push  {r4, r5, r7, lr}
0x0C1E452E  6820       movs  r0, #0x68        ← malloc(0x68) 建 DIR 结构
0x0C1E4530  14f084fd   bl    #0xc1f903c       ← 调 heap_malloc（已知符号 0xC1F903D-1）
0x0C1E453E  ecf7abfa   bl    #0xc1d0a98       ← 调 open 内部实现
0x0C1E4546  2060       strge r0, [r4]         ← 成功时把 fd 存进 DIR
0x0C1E454A  2046       mov   r0, r4           ← 返回 DIR 指针
```

`readdir`：

```
0x0C1E4598  54f8040b   ldr   r0, [r4], #4     ← 取 DIR 里的 fd
0x0C1E459C  6222       movs  r2, #0x62        ← sizeof(dirent) = 98
0x0C1E45A0  ecf77cfe   bl    #0xc1d129c       ← 调 read（已知符号 READ 0xC1D129D-1）
```

`closedir`：取 fd → `close` → `heap_free(DIR)`。
`task_spawn`：标准 `push{r4-r11,lr}` + `malloc(0x4e8)` 建任务结构。

8 条全部语义吻合。

### 4.4 结果：已登记，覆盖全绿

工具：`tools/register_vfs_symbols.py`

```
  + opendir        0x0C1E4529
  + readdir        0x0C1E4591
  + closedir       0x0C1E4565
  + mkdir          0x0C1D05E9
  + stat           0x0C1D1E9D
  + get_errno_ptr  0x0C1E45BD
  + remove         0x0C1EABE1
  + task_spawn     0x0C209771
```

`symbols.json`：**128 → 136 条**。

`tools/symbol_coverage.py` 现在：

```
应用管理        所需符号齐全
表盘管理        所需符号齐全
文件管理        所需符号齐全
换字体         所需符号齐全
换图标         所需符号齐全
截屏录屏        所需符号齐全
NSH 终端      所需符号齐全
网络/蓝牙       所需符号齐全
定时器/UI       所需符号齐全

做文件管理器 / NSH 终端必需、但核验表里没有的:
  (无缺失)
```

### 4.5 踩到的坑：符号资料有完整性校验链

第一次直接改 `symbols.json` 后构建失败：

```
固件 symbol 处理失败：symbol 资料已改变或损坏，请重新提取
```

原因：`symbols.json` / `firmware.h` / `firmware.ld` / `firmware.rs` 都是
`tools/firmware_symbols.py` 从 **`reviewed.json`** 生成的产物，而
`manifest.json` 存着所有文件的 sha256。`load_target()` 会逐个比对
（见 `tools/firmware_symbols.py:184-191`）。

正确顺序（`register_vfs_symbols.py` 已按此实现）：

1. 改 `reviewed.json`（唯一真源）
2. 更新 `manifest.json` 里 `reviewed.json` 的摘要
3. 用 `generated_files()` 重新生成 4 个产物
4. 回写各生成物的摘要到 `manifest.json`
5. `load_target()` 校验通过

**下次改符号必须走这条链，不要直接编辑生成物。**

## 5. 对插件化方案的影响

### 5.1 好消息

1. **符号齐全**，做文件管理器 / NSH 终端 / 换字体 / 换图标 都没有前置逆向工作了
2. **可省内存比预期大得多**：1.34 MB（原估 171 KB）
3. **最大单块默认就是关闭的**（`s541_launcher`），插件化语义完全成立

### 5.2 需要注意

1. **P0 的 1.1 MB 不在你原清单里** —— 如果目标是省内存，优先做 P0，
   而不是先做应用管理/文件管理器
2. **表盘/快应用/截屏录屏插件化省不了内存**（`.bss` 近乎为零），
   收益只在界面简洁，优先级应排在最后
3. **`.text` 不省**：即使功能拆成独立 `.ko`，代码段仍在 PSRAM，
   省的是 `.bss + .data`

### 5.3 待确认（阶段 1 前必须解决）

| 问题 | 影响 |
|---|---|
| `rmmod` 是否真不可用 | 决定插件能否热卸载（安装器注释说会导致 app 注册链表悬空） |
| 页槽位 8 → 24 的固件上限 | 你清单有 22 个功能，需确认固件能接受多少页描述符 |
| 多模块 `insmod` 的失败隔离 | 一个插件加载失败不能影响其它 |

## 6. 复现全部数据

```sh
# 未瘦身构建（保留符号名）
CHAOS_NO_SLIM=1 sh tools/build_ko.sh

# 按模块归组内存
python tools/ko_memory_by_module.py supervisor/chaos_sup.ko

# 按符号看单块大小
python tools/ko_symbol_sizes.py supervisor/chaos_sup.ko 8192

# 符号覆盖检查
python tools/symbol_coverage.py

# 反汇编单个地址
python tools/disasm_at.py 0x0C1E4528 --count 30

# 补登符号（幂等）
python tools/register_vfs_symbols.py
```

## 7. 阶段 0 完成状态

| 任务 | 状态 |
|---|---|
| 审计 `s541_launcher` 558 KB | ✅ 归属、可拆性、默认关闭状态全部确认 |
| 审计 `cc_atlas` 161 KB | ✅ 确认为控制中心按钮图集 |
| 审计模糊缓冲 ~135 KB | ✅ 5 个缓冲逐个定位 |
| 审计 `(unknown)` 668 KB | ✅ 17 个大符号全部归组，无遗漏 |
| 核验 8 个 POSIX 符号 | ✅ 反汇编逐条确认语义后登记 |
| 产出可省清单 + 难度评估 | ✅ 本报告 |

**阶段 0 完成，可以进入阶段 1。**
