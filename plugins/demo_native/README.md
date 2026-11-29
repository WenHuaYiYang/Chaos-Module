# 原生插件样本

验证插件框架的最小可用实现。**只证明"能加载、能握手"这一层**，不画界面。

## 它做什么

1. 在 ctor 里注册 `/dev/chaos_plugin_00`
2. 让宿主能读到合法的 `PluginStatus`（`state=READY`、`abi`/`fw_hash` 匹配）
3. 接住宿主的 `BIND_PAGE` / `REFRESH` / `DISABLE` 命令并记录

## 它不做什么（刻意）

- 不画界面（页面内容要等宿主把 root 对象指针传下来）
- 不碰任何固件状态

**为什么先做这么小的样本**：原生插件是独立 `.ko`，与宿主没有符号链接，
全靠 ABI 约定通信。先把"注册节点 → 宿主读到状态 → 下发命令 → 插件收到"
这条链跑通，再去拆功能。否则拆了 10 个模块才发现 ABI 有问题，返工量太大。

## 构建

```sh
python tools/build_plugin.py plugins/demo_native/plugin.c --slot 0
```

产物 `plugin.ko`（约 2.6 KB），验证项：

```
.text      412       ← 代码真的进产物了
.rodata     64
.bss       276
.init_array  4       ← ctor 会执行
未定义符号 0 个       ← 模块没有符号解析阶段，必须为 0
```

## 部署

```sh
# 目录号 = 槽位 + 1，两位十进制
/data/chaos/plugins/01/plugin.ko
/data/chaos/plugins/01/plugin.cfg
```

`plugin.cfg`：

```
id=demoplug
name=演示插件
kind=native
granted=0
events=0
```

**`kind=native` 是必须的** —— 没有这一行，VM 扫描器会把原生插件目录当成
VM 插件去读 `entry=xxx.cxb`，然后报"字节码损坏"。加上之后 VM 装载器
直接跳过（返回 `LoadError::NativePlugin`），交给 `plugin_native` 探测。

## 验证要点

开机后（重启才生效，因为 `rmmod` 不可用）：

1. **节点存在**：`ls /dev/chaos_plugin_00`
2. **状态块可读**：
   ```sh
   dd if=/dev/chaos_plugin_00 of=/data/chaos/st.bin bs=192 count=1
   ```
   用 Python 解：
   ```python
   import struct
   w = struct.unpack('<48I', open('st.bin','rb').read())
   # w[0] = 0x31504843 ("CHP1")
   # w[1] = 1 (ABI 版本)
   # w[2] = 0 (槽位)
   # w[3] = 1 (READY)
   ```
3. **命令可达**：宿主每 2 秒探测一轮，探到 READY 就会下发 `BIND_PAGE`。
   之后读状态块，`w[4]`（pages 字段，样本里拿来做命令计数）应该 > 0
4. **失败隔离**：故意把 `plugin.cfg` 的 `kind=` 改成 `vm`，重启后应该看到
   `/data/chaos/plugins.state` 里 `p00=fail`，而其它插件不受影响

## 已知限制

- 槽位号在源码里写死为 `00`（`DEV_PATH` 常量）。多槽位时需要构建时改，
  或者改成由 `plugin.cfg` 传入 —— 后者更好但需要 ABI 扩展，先不做。
- 不注册页面，所以设置页里不会出现它的入口。这是有意的：先验 ABI，
  页面绑定是下一步。
