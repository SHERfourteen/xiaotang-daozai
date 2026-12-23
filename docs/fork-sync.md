# Fork 同步与本地更新

本仓库是上游 [Renly1994/xiaotang-daozai](https://github.com/Renly1994/xiaotang-daozai) 的 fork，在保留上游功能的同时长期带着竖向任务栏停靠改动。自动同步、预发布包和本地更新都只通过 fork 仓库完成。

## 分支与远端

| 名称 | 用途 |
|---|---|
| `origin` | 本仓库 fork：`SHERfourteen/xiaotang-daozai`，用于同步、发布 `fork-latest` 和日常推送。 |
| `upstream` | 上游官方仓库：`Renly1994/xiaotang-daozai`，只读取，不向它推送。 |
| `main` | 上游 `main` 的直接同步线，只额外包含本仓库的自动化文件（同步工作流、本地更新脚本、本说明等）。 |
| `feat/vertical-taskbar-dock` | 仅包含竖向任务栏停靠的两笔改动，始终基于 `upstream/main` 做 rebase，绝不混入自动化文件。 |

- 自动化文件只提交到 `main`；功能分支不携带 `.github/workflows`、`scripts/fork-update-local.ps1` 等 fork 专属文件。
- `main` 用 merge 跟随上游，功能分支用 rebase 保持只有自己的提交；推送功能分支使用 `--force-with-lease`。
- 不要把 `main` 上的自动化提交合入功能分支，也不要在功能分支里修改自动化文件。

## 自动同步工作流

工作流文件：`.github/workflows/sync-upstream.yml`。

触发方式：每天 09:17（北京时间，UTC `17 1 * * *`）定时运行，或在 GitHub Actions 页面手动触发 `workflow_dispatch`。

执行顺序：

1. 拉取 `upstream/main` 以及 `origin` 的 `main`、`feat/vertical-taskbar-dock`。
2. 将 `upstream/main` merge 进 `main`。
3. 将 `feat/vertical-taskbar-dock` rebase 到 `upstream/main`；冲突时自动 `git rebase --abort` 并使工作流失败。
4. 运行 taskbar 与 side_dock 的库测试：
   `cargo test --locked --features sdk-js,sdk-material --lib taskbar -- --test-threads=1`
   `cargo test --locked --features sdk-js,sdk-material --lib side_dock -- --test-threads=1`
5. 构建发布二进制：`daozai.exe` 与 `daozai-codex-adapter.exe`。
6. 推送同步结果：`main` 普通推送，功能分支用 `--force-with-lease` 推送。
7. 上传 Actions Artifact，并更新 `fork-latest` 预发布 Release。

仅当 `main` 或功能分支相对远端有变化，或本次是手动触发（`workflow_dispatch`）时，才执行测试、构建和发布；无上游变化且非手动触发的定时任务不构建、不更新 Release。

产物位置：

- Actions Artifact：`daozai-fork-windows-x64`，包含 `daozai.exe` 与 `daozai-codex-adapter.exe`，保留 30 天。在 [Actions 工作流页面](https://github.com/SHERfourteen/xiaotang-daozai/actions/workflows/sync-upstream.yml) 的对应运行记录中下载。
- 预发布 Release：[fork-latest](https://github.com/SHERfourteen/xiaotang-daozai/releases/tag/fork-latest)。
  - 本地更新脚本使用的固定下载地址：<https://github.com/SHERfourteen/xiaotang-daozai/releases/download/fork-latest/daozai.exe>
  - 适配器：<https://github.com/SHERfourteen/xiaotang-daozai/releases/download/fork-latest/daozai-codex-adapter.exe>

## 冲突或测试失败

工作流任一步失败都会停止，后续推送、产物和 Release 不会执行；GitHub Actions 会标记失败，并按账号通知设置发送邮件。先看失败步骤日志，再在本地修复：

```powershell
# 可选：提前启用 rerere，后续冲突可复用以前的手动解决结果
git config rerere.enabled true

git fetch upstream main --force
git fetch origin main feat/vertical-taskbar-dock --force

# 1) 同步 main（有冲突则解决后 git add + git commit）
git switch main
git merge upstream/main
git push origin main

# 2) 对功能分支 rebase（有冲突则解决后 git add + git rebase --continue）
git switch -C feat/vertical-taskbar-dock origin/feat/vertical-taskbar-dock
git rebase upstream/main

# 3) 跑与工作流相同的测试和构建
cargo test --locked --features sdk-js,sdk-material --lib taskbar -- --test-threads=1
cargo test --locked --features sdk-js,sdk-material --lib side_dock -- --test-threads=1
cargo build --locked --release --features sdk-js,sdk-material --bin daozai --bin daozai-codex-adapter
git push --force-with-lease origin feat/vertical-taskbar-dock
```

- 若上游改动导致功能分支需要适配，只在 `feat/vertical-taskbar-dock` 上修改，并把修复并入对应提交，保持该分支只含竖向任务栏改动，不引入自动化文件。
- 修复并推送后，到 Actions 页面手动触发一次 `workflow_dispatch`，重新生成 Artifact 并更新 `fork-latest`；此时远端已无差异，下一次定时任务不会再自动构建。
- `git rerere` 只复用你以前解决过的冲突；新冲突仍需手动解决，每次都要检查结果并重新运行测试。

## 本地更新

在仓库根目录运行（PowerShell 5.1 或更高版本）：

```powershell
powershell -ExecutionPolicy Bypass -File scripts\fork-update-local.ps1
powershell -ExecutionPolicy Bypass -File scripts\fork-update-local.ps1 -CheckOnly
powershell -ExecutionPolicy Bypass -File scripts\fork-update-local.ps1 -InstallDir "D:\Apps\Daozai" -NoRestart
```

- 默认安装目录：`%LOCALAPPDATA%\Programs\Daozai`；下载缓存：`%TEMP%\daozai-fork-update\daozai.exe`。
- 下载后要求文件大于 20MB 且前两字节为 `MZ`；与已安装文件 SHA256 相同则输出 `already up to date` 并以 0 退出；未安装则继续全新安装。
- `-CheckOnly` 只下载、校验、比较，不结束进程、不替换、不重启，也不在安装目录写日志；`-NoRestart` 表示替换后不自动启动。
- `-ReleaseUrl` 可覆盖下载地址，但只接受 `https://github.com/` 开头；`-InstallDir` 可指定其他安装目录。
- 实际更新时只结束 Path 位于安装目录内的 `daozai` 进程（先 `CloseMainWindow`，等待最多 5 秒，未退出再 `Stop-Process -Force`），不碰其他路径的 `daozai`。
- 旧文件备份到 `<安装目录>\backup\daozai-yyyyMMdd-HHmmss.exe`，覆盖后校验 SHA256，失败自动还原；成功且未指定 `-NoRestart` 时启动新版。
- 日志追加到 `<安装目录>\backup\update-local.log`。脚本只替换 `daozai.exe`，不更新 `daozai-codex-adapter.exe`。

更新后做一次冒烟检查（自定义安装目录时替换 `$install`）：

```powershell
$install = Join-Path $env:LOCALAPPDATA 'Programs\Daozai'
$exe = Join-Path $install 'daozai.exe'
$new = Join-Path $env:TEMP 'daozai-fork-update\daozai.exe'
Get-Item -LiteralPath $exe | Select-Object FullName, Length, LastWriteTime
(Get-Item -LiteralPath $exe).VersionInfo | Select-Object FileVersion, ProductVersion
Get-FileHash -LiteralPath $exe -Algorithm SHA256
(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $new -Algorithm SHA256).Hash
Get-Process -Name daozai -ErrorAction SilentlyContinue | Select-Object Id, Path, StartTime
Get-Content -LiteralPath (Join-Path $install 'backup\update-local.log') -Tail 20
```

## 回滚

每次替换前脚本都会把旧的 `daozai.exe` 备份到 `<安装目录>\backup\daozai-yyyyMMdd-HHmmss.exe`，更新失败会自动还原。需要手动回滚时，先完全退出岛仔，再挑一个备份覆盖回去：

```powershell
$install = Join-Path $env:LOCALAPPDATA 'Programs\Daozai'
Get-ChildItem -LiteralPath (Join-Path $install 'backup') -Filter 'daozai-*.exe' |
    Sort-Object Name -Descending | Select-Object FullName, Length, LastWriteTime
Copy-Item -LiteralPath (Join-Path $install 'backup\daozai-20261223-101700.exe') -Destination (Join-Path $install 'daozai.exe') -Force
```

把示例文件名换成实际选中的备份；`backup\update-local.log` 可帮助确认每次替换和还原记录。脚本备份的是“更新前的本机版本”；若还想退回官方原版，请自行保留一份官方 `daozai.exe` 或官方安装包，退出岛仔后手动覆盖或重装（官方包会覆盖 fork 版）。

## 注意：内置自动更新指向官方上游

岛仔内置的自动更新把官方上游 `Renly1994/xiaotang-daozai` 写死在程序里，`auto_update=0` 只是不自动更新，不会把更新源切换到本 fork。设置页里的“立即更新”或官方安装包仍可能下载并覆盖成上游版本，导致竖向任务栏改动丢失：

- 不要点击岛仔设置里的“立即更新”，也不要运行官方安装包来升级 fork 版。
- 更新 fork 版只用上面的脚本（可先加 `-CheckOnly` 确认），或手动下载 `fork-latest` 的 `daozai.exe` 覆盖并保留备份。
- 如不小心被官方版本覆盖，用脚本重新更新回 fork 版，或从 `backup\daozai-*.exe` 还原。
