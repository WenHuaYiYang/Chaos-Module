/* 把 clang 产出的 section 名归拢成 NuttX modlib 期望的形状。
 *
 * 结构与 `chaos-fetch/tun_module.ld` 同构 —— 那份是 043 实机验证过的
 * 同场景配置，差异只能少不能多。历史教训：本脚本曾经把 .ARM.exidx
 * 保留下来（而不是丢弃），结果插件 .ko 里带了一张 unwind 表，
 * 而模块用 -fno-unwind-tables 编译，表里引用的 personality 符号在
 * 模块内不存在。insmod 时加载器解析不到，模块被拒 —— 表现为
 * "插件文件在、手机提示装好了，但设置页永远看不到"。
 *
 * 两条必须遵守：
 *   1. .ARM.exidx / .ARM.extab 一律 /DISCARD/，绝不进模块。
 *   2. .init_array 必须 KEEP —— 构造函数靠它被 modlib 调用；一旦被
 *      --gc-sections 或类似机制回收，插件的 ctor 不会执行，
 *      /dev/chaos_plugin_NN 也就不会建出来。
 */

SECTIONS
{
    .text : ALIGN(4)
    {
        *(.text)
        *(.text.*)
        *(.glue_7)
        *(.glue_7t)
        *(.vfp11_veneer)
    }

    .rodata : ALIGN(8)
    {
        *(.rodata)
        *(.rodata.*)
        *(.rodata.str1.1)
        *(.rodata.cst8)
    }

    .data : ALIGN(4)
    {
        *(.data)
        *(.data.*)
    }

    .bss : ALIGN(4)
    {
        *(.bss)
        *(.bss.*)
        *(COMMON)
    }

    .init_array : ALIGN(4)
    {
        KEEP(*(.init_array))
        KEEP(*(.init_array.*))
    }

    .fini_array : ALIGN(4)
    {
        KEEP(*(.fini_array))
        KEEP(*(.fini_array.*))
    }

    /DISCARD/ :
    {
        *(.ARM.exidx*)
        *(.ARM.extab*)
        *(.comment)
        *(.llvm_addrsig)
        *(.note.GNU-stack)
        *(.debug*)
        *(.llvmbc)
        *(.llvmcmd)
    }
}
