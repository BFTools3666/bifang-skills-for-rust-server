# bifang-skills-for-rust-server

本规则适用于本能力包源码。

- 在 `main` 维护源码。改动前用同级 Harness 的 `branch sync --root <仓库根>` 同步远端，获授权后推送 `main` 并核对远端提交 SHA。
- 保持 `pack.json`、Skills、表单和实际 hook 路径一致。辅助脚本使用 Node.js 标准库。Rust 构建沿用设备共享 Cargo 目录设置。
- 变更 Skill 或 hook 后，从 Harness 检出目录运行 `node scripts/harness.mjs validate --packs-dir ..`，并执行受影响的检查。修改服务模板时在模板目录运行 `cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings` 和 `cargo test --locked`。
