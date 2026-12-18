# 管理后台来源与许可说明 / Admin console attribution and license

本目录的管理界面基于 nezhahq/admin-frontend 的 v2.12.0 版本（提交 e758ec47b9）移植，上游以 WTFPL v2 许可发布，许可证副本见同目录的 LICENSE.admin-frontend。移植内容包括头部导航、主题切换、表格、弹窗、设置页分区与三语翻译等界面结构。
The admin console in this directory is ported from nezhahq/admin-frontend v2.12.0 (commit e758ec47b9), released under the WTFPL v2 license; a copy of the license is in LICENSE.admin-frontend in this directory. The port covers the header navigation, theme toggle, tables, dialogs, settings sections and the three-language translations.

移植时只替换了数据访问、鉴权与路由前缀：接口改为 Lanx 自有的管理 API 与会话 Cookie，路由前缀改为 /admin，未实现页面保留原版布局并显示居中提示。第三方依赖遵循各自包内的许可证。
Only data access, authentication and the route prefix were replaced during the port: APIs use Lanx's own admin API and session cookie, the route prefix is /admin, and pages without a backend keep the original layout with a centered tip. Third-party dependencies follow the licenses in their own packages.
