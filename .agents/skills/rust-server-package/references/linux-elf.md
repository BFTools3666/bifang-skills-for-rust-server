# Linux 动态链接 ELF 去符号验收

需要精简 Linux 动态链接程序时，保留可追溯的原件或独立调试信息。仅对归档副本使用与目标兼容的 [strip](https://sourceware.org/binutils/docs/binutils/strip.html)，按目标 ABI 和排障需求选择选项。以下检查适用于启用了这一步的项目。

1. 记录原件摘要，处理副本并归档后复核原件未变。从最终 ZIP 解出程序，后续检查和启动都使用这个文件。
2. 可用 [GNU readelf](https://sourceware.org/binutils/docs/binutils/readelf.html) 的 `-W -h -l -d -V -S` 检查架构、解释器、动态依赖、符号版本和节表。按目标环境核对 ABI，按项目约定确认移除了哪些调试段和普通符号表 `.symtab`，保留动态链接需要的 `.dynsym`。
3. 用仍含 `.debug_info` 的对照文件验证检查能发现残留，再在目标环境启动解包后的程序。最小验证可用只输出固定字符串的进程，核对输出及退出状态。
