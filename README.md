# 网易邮箱标签 · NetEase Mail Tags

适用于带有外置插件中心的 [雁信（Anser）](https://github.com/ansermail/anser) 桌面客户端。它把网易网页邮箱标签显示在雁信侧栏，并可将有邮件的标签同步为本地标签。

## 安装

在雁信中打开 **插件 → 添加插件 → 从 GitHub 安装**，粘贴 `https://github.com/ansermail/anser-plugin-netease-tags`，检查权限后选择 **安装并启用**。进入插件详情可连接网易邮箱、同步和管理本地标签设置。

适用于支持插件 API v2 和网页邮箱标签扩展点的宿主构建。可在侧栏查找「插件」工作区。

## 数据与发布

网易网页登录、账号会话及邮件与标签的关联由雁信桌面客户端处理。插件包提供网页登录范围、请求权限和 WebAssembly 模块。模块实现网易网页标签查询、协议解析和同步分页，雁信提供通用的会话与标签接口。启用后可手动发起网易标签同步，停用或卸载会停止插件入口和后续同步，现有数据保留在雁信。

更新 `plugin.json` 的版本后创建对应的 `v<版本>` 标签。发布工作流运行 Rust 测试，把模块编译到 `wasm32-unknown-unknown`，再通过 `python3 scripts/package.py` 生成 `anser-plugin.zip` 并上传至 GitHub Release。许可见 [LICENSE](LICENSE)。

## English

Install from **Plugins → Add plugin → Install from GitHub** using `https://github.com/ansermail/anser-plugin-netease-tags`. Use an Anser desktop build with the Plugins workspace and plugin API v2. Anser manages the NetEase session and existing local tags. Opening the installed plugin lets you manage the connection and start syncing.
