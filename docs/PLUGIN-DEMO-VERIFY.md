# 原生插件样本验证指南

> 这是插件框架的**第一个可跑通的端到端样本**。目标不是功能，是证明
> "插件能加载 → 宿主能握手 → 命令能双向传递"这条链。

## 0. 现状

| 项 | 状态 |
|---|---|
| 插件 `.ko` 构建 | ✅ 2,588 B，`.text` 412 / `.bss` 276 |
| ABI 与宿主一致 | ✅ `tools/check_plugin_abi.py` 全绿 |
| 宿主框架就绪 | ✅ 阶段 1 完成 |
| 真机加载验证 | ❌ **未做**（需要你操作） |

## 1. 构建产物

```sh
# 1. 构建插件
python tools/build_plugin.py plugins/demo_native/plugin.c --slot 0

# 2. 校验 ABI（跨文件比对，防布局不一致）
python tools/check_plugin_abi.py plugins/demo_native/plugin.ko

# 3. 打包成部署结构
python tools/pack_plugins.py
```

产物：`dist/plugins/01/plugin.ko` + `plugin.cfg`

## 2. 部署到设备

**设备必须是 Shut Down 状态**（Mirage 的 GUI 会占用 console）。

```pwsh
$M = 'C:\Program Files\Mirage\miragectl.exe'

# 目录号 01 = 槽位 0 + 1
& $M fs put <设备ID> nand_data dist/plugins/01/plugin.ko   /chaos/plugins/01/plugin.ko
& $M fs put <设备ID> nand_data dist/plugins/01/plugin.cfg  /chaos/plugins/01/plugin.cfg
```

然后启动设备。**开机脚本会自动 `insmod`**（因为 `plugin.ko` 存在）。

## 3. 验证步骤

### 3.1 节点存在

```sh
ls /dev/chaos_plugin_00
```

期望：文件存在。

**失败排查**：
- 节点不存在 → 看 `/data/chaos/plugins/01/insmod.log`（开机脚本写的）
- `insmod` 失败 → 大概率是固件指纹不匹配或 `register_driver` 返回非 0

### 3.2 状态块可读

```sh
dd if=/dev/chaos_plugin_00 of=/data/chaos/st.bin bs=192 count=1
```

拿下来解：

```python
import struct
w = struct.unpack('<48I', open('st.bin','rb').read())
print(f"magic  = 0x{w[0]:08X}")   # 期望 0x31504843 ("CHP1")
print(f"abi    = {w[1]}")          # 期望 1
print(f"slot   = {w[2]}")          # 期望 0
print(f"state  = {w[3]}")          # 期望 1 (READY)
print(f"cmd_n  = {w[4]}")          # 命令计数（宿主探测后会增长）
```

**期望**：magic/abi/slot/state 全对，`cmd_n` 在宿主探测后 > 0。

### 3.3 宿主握手

宿主每 40 拍（约 2 秒）探测一轮。探到 READY 后会：
1. 下发 `BIND_PAGE`（页号 = 62 + 槽位）
2. 之后每次页面重建下发 `REFRESH`

**验证方式**：等 5 秒后再读一次状态块，`cmd_n`（`w[4]`）应该比第一次大。

### 3.4 失败隔离（重要）

故意制造失败，确认不影响其它：

```sh
# 把 kind 改成 vm，让 VM 扫描器去处理它（会失败）
echo "id=demoplug
name=演示插件
kind=vm
entry=nothere.cxb
granted=0
events=0" > /data/chaos/plugins/01/plugin.cfg
```

重启后：

```sh
cat /data/chaos/plugins.state
# 期望看到 p00=fail（或 VM 侧记录 BadCode）
```

**关键**：其它插件（如果装了）应该仍然正常。这是你要求的失败隔离。

## 4. 已知限制

| 限制 | 原因 |
|---|---|
| 槽位号写死在源码 | `DEV_PATH = "/dev/chaos_plugin_00"`。多槽位需构建时改，或扩展 ABI 让清单传槽位 |
| 不注册页面 | 刻意。先验 ABI，页面绑定是下一步 |
| 不画界面 | 页面内容要等宿主把 root 对象指针传下来 |
| 重启才生效 | `rmmod` 会让 app 注册链表悬空，只能重启 |

## 5. 如果验证失败

收集这三样，能定位绝大多数问题：

1. `/data/chaos/plugins/01/insmod.log` —— 模块加载失败原因
2. `/data/chaos/plugins.state` —— 开机脚本记的成功/失败
3. 状态块 dump（3.2 那条命令）

另外宿主侧有诊断：调试页会打印原生插件就绪数
（`PLUGIN_COUNT` 命令把 `ready_count` 写进状态块槽位区第 0 格）。

## 6. 通过之后

框架跑通就可以开始拆功能了。按阶段 0 审计的收益排序：

| 优先级 | 功能 | 可省 RAM | 备注 |
|---|---|---:|---|
| P0 | Super Launcher | 558,528 B | 默认关闭，收益最大 |
| P0 | 灵动点像素 | 302,161 B | 默认关闭 |
| P0 | 毛玻璃缓冲 | 198,367 B | 随美化启用 |
| P0 | 控制中心图集 | 161,280 B | 随毛玻璃启用 |
