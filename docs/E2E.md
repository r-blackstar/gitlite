# 端到端测试（e2e）复现说明

> 对应测试：`src/git.rs::tests::e2e_user_push_journey`
> 该测试默认 **不运行**（`#[ignore]`），因为它需要一个可访问的 Git 服务端。

## 它验证什么

真实环境跑完「第一次用 Git 的人」的完整旅程（零 mock，真实 git 子进程 + 真实 HTTP）：

1. 服务端建一个空仓库（Gitea `POST /user/repos`）
2. 本地 `git init` → 设置身份 → 关联远程（http + 端口，v2.0.1 事故场景）
3. 保存凭据 → `ls-remote` 验证登录
4. 改文件 → 勾选 → 提交 → 首次推送（断言不是 up-to-date）
5. 服务端 API 确认提交到达
6. 断言「推送后凭据仍被识别为已保存」（防 `%3a` 回写误判回归）
7. 二次推送 → 断言 up-to-date 文案
8. 清理：删远程仓库、临时目录、测试数据目录（`E2eCleanup` Drop 守卫，断言失败也会执行）

## 环境变量

| 变量 | 必填 | 说明 |
|---|---|---|
| `GITLITE_E2E_TOKEN` | ✅ | 服务端访问令牌（如 Gitea Settings → Applications → 生成，勾选 repo 权限） |
| `GITLITE_GIT` | 建议 | 便携 git 的路径；不设时用 exe 旁 `git/`（`cargo test` 下 exe 在 target 里，通常要显式指定） |
| `GITLITE_E2E_BASE` | 否 | 仓库访问根地址，默认 `http://git.example.com:3000`（请改成你自己的服务端） |
| `GITLITE_E2E_API` | 否 | API 根地址，默认 `http://git.example.com:3000/api/v1`（请改成你自己的服务端） |
| `GITLITE_E2E_OWNER` | 否 | 仓库所属用户/组织，默认 `git` |
| `GITLITE_E2E_USER` | 否 | HTTP 认证用户名，默认 `git` |

## 运行方式

```bash
# Windows / Git Bash（示例）
export GITLITE_E2E_TOKEN="<令牌>"
export GITLITE_GIT="D:/Download/gitlite/git/cmd/git.exe"
cargo test -- --ignored e2e_user_push_journey --nocapture
```

预期输出：`1 passed`，耗时数秒（真实网络往返），并打印 `e2e 全程通过：<url>`。

## 注意事项

- 测试会把数据目录重定向到系统临时目录（`GITLITE_DATA_DIR`），不会再往 `target/` 里写令牌；
  若中途异常退出，检查 `%TEMP%\gitlite-e2e-*` 是否有残留。
- 清理阶段若输出「远程测试仓库删除失败，请手动清理」，按提示到服务端删除。
- 该测试是发版前门禁的一部分：至少在一个能访问服务端的环境跑通一次。
