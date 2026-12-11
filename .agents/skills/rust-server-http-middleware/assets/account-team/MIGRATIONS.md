# 迁移记录

按时间记录需要已部署数据库手动处理的变更。新建的数据库直接运行 `migrate(&db)` 或宿主迁移器，不需要处理这里的条目。宿主为旧库编写迁移时，以对应条目的判断条件和 SQL 为准。

## 2026-12-11 迁移台账从 SQLx 改为 SeaORM

**适用范围**：用旧版参考实现建过表的 SQLite 数据库。判断依据是库中存在 `_sqlx_migrations`，并已记录 `accounts`、`teams` 和 `verification` 三条迁移。

**变化**：表、索引和视图都不变。迁移台账从 SQLx 的 `_sqlx_migrations`（版本 1 至 3）改为 SeaORM 的 `seaql_migrations`，三条迁移改用下列名称：

| SQLx 版本 | SQLx 描述 | SeaORM 版本名 | 迁移文件 |
| --- | --- | --- | --- |
| 1 | accounts | `account_team_0001_accounts` | `migrations/0001_accounts.sql` |
| 2 | teams | `account_team_0002_teams` | `migrations/0002_teams.sql` |
| 3 | verification | `account_team_0003_verification` | `migrations/0003_verification.sql` |

**不处理的后果**：SeaORM 迁移器找不到这三条记录，会重新执行 `CREATE TABLE accounts`，报 `table accounts already exists` 后启动失败。已有数据不会被改动。

**升级步骤**：

1. 停止写入并备份数据库文件，例如 `sqlite3 app.db ".backup app.before-seaorm.db"`。登记 SQL 需要 SQLite 3.38 或更高版本（用到 `unixepoch()`），先用 `sqlite3 --version` 确认。
2. 核对旧台账：

   ```sql
   SELECT version, description, success FROM _sqlx_migrations
   WHERE description IN ('accounts', 'teams', 'verification')
   ORDER BY version;
   ```

   须恰好返回 3 行，三个描述各一行，且 `success` 均为 `1`。宿主曾把这些文件并入自己的 SQLx 迁移序列时，版本号可能不同，按描述核对。少于 3 行、同一描述出现多行或任何一行 `success` 不为 `1` 时，说明旧库的结构不完整或台账有异常，停止升级并排查，不要登记。
3. 在一个事务里登记三条迁移。表结构与 `sea-orm-migration` 2.0.4 自建的台账一致，已存在时沿用，重复执行不会产生重复记录：

   ```sql
   BEGIN IMMEDIATE;
   CREATE TABLE IF NOT EXISTS seaql_migrations (
       version varchar NOT NULL PRIMARY KEY,
       applied_at bigint NOT NULL
   );
   INSERT INTO seaql_migrations (version, applied_at) VALUES
       ('account_team_0001_accounts', unixepoch()),
       ('account_team_0002_teams', unixepoch()),
       ('account_team_0003_verification', unixepoch())
   ON CONFLICT (version) DO NOTHING;
   COMMIT;
   ```

   `applied_at` 是 Unix 秒。重复执行时已有记录保持原值。登记后到部署新版本之前，旧版本可以继续运行，它只读 `_sqlx_migrations`。

4. 部署新版本。宿主 `MigratorTrait::migrations()` 须包含 `migrations()` 返回的三条迁移，否则迁移器会因台账中有未知版本而拒绝启动。写法是在宿主迁移列表末尾追加：

   ```rust
   fn migrations() -> Vec<Box<dyn MigrationTrait>> {
       let mut list: Vec<Box<dyn MigrationTrait>> = vec![/* 宿主自己的迁移 */];
       list.extend(bifang_reference_account_team::migrations());
       list
   }
   ```

   启动后用 `SELECT version FROM seaql_migrations WHERE version LIKE 'account_team_%'` 核对仍为 3 行。
5. `_sqlx_migrations` 保留为历史记录。宿主自己的迁移仍由 SQLx 管理时不要删除该表。

**回退**：旧版本只读 `_sqlx_migrations`，不受 `seaql_migrations` 影响，直接部署旧版本即可。
