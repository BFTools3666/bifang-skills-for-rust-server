//! Team membership and role checks scoped to the persisted organization.

use std::collections::BTreeSet;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};
use uuid::Uuid;

use crate::account::Session;
use crate::{ApiError, AppState, ok};

const MANAGEMENT: &[&str] = &[
    "team.settings.read",
    "team.settings.update",
    "team.members.read",
    "team.members.invite",
    "team.members.remove",
    "team.members.nickname.update",
    "team.members.roles.assign",
    "team.roles.read",
    "team.roles.create",
    "team.roles.delete",
    "team.roles.permissions.update",
];
const LEAVE: &str = "team.leave";
const INVITE_SECONDS: i64 = 7 * 86_400;
const MEMBERSHIPS_LIMIT: i64 = 100;
const ROLES_LIMIT: i64 = 100;

#[derive(Debug, Serialize)]
pub(crate) struct OrgProfile {
    id: String,
    name: String,
    owner_id: String,
    is_default: bool,
}

type OrgRow = (String, String, String);
type InvitationRow = (String, String, String, String, i64, i64);

#[derive(Clone, Debug, sqlx::FromRow)]
struct MemberRow {
    id: String,
    account_id: String,
    organization_id: String,
    display_name: String,
    owner: bool,
    version: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct RoleRow {
    id: String,
    code: String,
    name: String,
    protected: bool,
    version: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Member {
    id: String,
    account_id: String,
    organization_id: String,
    display_name: String,
    role: &'static str,
    status: &'static str,
    version: i64,
    permissions: Vec<String>,
    role_ids: Vec<String>,
    role_names: Vec<String>,
    can_remove: bool,
    can_assign_roles: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Team {
    id: String,
    name: String,
    owner_account_id: String,
    user: Member,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Role {
    id: String,
    organization_id: String,
    code: String,
    name: String,
    protected: bool,
    version: i64,
    permissions: Vec<String>,
    can_manage: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Invitation {
    id: String,
    organization_id: String,
    organization_name: String,
    account_id: String,
    status: String,
    version: i64,
    expires_at: i64,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Command {
    organization_id: String,
    member_id: String,
    invitation_id: String,
    nickname: String,
    name: String,
    email: String,
    version: i64,
    codes: Vec<String>,
    role_id: String,
    role_ids: Vec<String>,
    code: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    organization_id: Option<String>,
    page: Option<i64>,
    size: Option<i64>,
}

impl Page {
    fn bounds(&self) -> Result<(i64, i64), ApiError> {
        let page = self.page.unwrap_or(1);
        let size = self.size.unwrap_or(25);
        if !(1..=100_000).contains(&page) || !(1..=100).contains(&size) {
            return Err(ApiError::BadRequest);
        }
        Ok((size, (page - 1) * size))
    }

    fn organization(&self) -> Result<&str, ApiError> {
        self.organization_id.as_deref().ok_or(ApiError::BadRequest)
    }
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new().nest(
        "/api/v1/auth/teams",
        Router::new()
            .route("/context", get(context))
            .route(
                "/{organization_id}/members/{subject_id}/permissions",
                get(permissions),
            )
            .route("/switch", post(switch))
            .route("/name", put(rename))
            .route("/invitations", get(invitations).post(invite))
            .route("/invitations/{action}", post(resolve_invitation))
            .route("/members", get(members))
            .route("/members/remove", post(remove))
            .route("/members/roles", put(assign_roles))
            .route("/members/nickname", put(rename_member))
            .route("/roles", get(roles).post(create_role).put(update_role))
            .route("/roles/remove", post(delete_role)),
    )
}

pub(crate) async fn create_personal_team(
    tx: &mut Transaction<'_, Sqlite>,
    account_id: &str,
    display_name: &str,
) -> Result<(), ApiError> {
    let org = id();
    let name: String = display_name.chars().take(60).collect();
    sqlx::query("INSERT INTO organizations (id, name, owner_id) VALUES (?, ?, ?)")
        .bind(&org)
        .bind(name)
        .bind(account_id)
        .execute(&mut **tx)
        .await?;
    let owner_role = insert_role(tx, &org, "owner", "Owner", true, MANAGEMENT).await?;
    insert_role(tx, &org, "member", "Member", true, &[LEAVE]).await?;
    let member = id();
    sqlx::query("INSERT INTO team_members (id, organization_id, account_id) VALUES (?, ?, ?)")
        .bind(&member)
        .bind(&org)
        .bind(account_id)
        .execute(&mut **tx)
        .await?;
    attach_role(tx, &org, &member, &owner_role).await?;
    select_team(tx, &org, account_id).await
}

pub(crate) async fn personal_team(
    db: &SqlitePool,
    account_id: &str,
) -> Result<Option<OrgProfile>, ApiError> {
    let owner: Option<OrgRow> =
        sqlx::query_as("SELECT id, name, owner_id FROM organizations WHERE owner_id = ?")
            .bind(account_id)
            .fetch_optional(db)
            .await?;
    Ok(owner.map(|(id, name, owner_id)| OrgProfile {
        id,
        name,
        owner_id,
        is_default: true,
    }))
}

fn id() -> String {
    Uuid::new_v4().to_string()
}

fn required_id(input: &str) -> Result<(), ApiError> {
    let parsed = Uuid::parse_str(input).map_err(|_| ApiError::BadRequest)?;
    if parsed.is_nil() || parsed.hyphenated().to_string() != input {
        return Err(ApiError::BadRequest);
    }
    Ok(())
}

fn display_name(value: &str, max: usize) -> Result<&str, ApiError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max {
        return Err(ApiError::BadRequest);
    }
    Ok(value)
}

fn version(expected: i64, actual: i64) -> Result<(), ApiError> {
    if expected < 1 {
        return Err(ApiError::BadRequest);
    }
    if expected != actual {
        return Err(ApiError::Conflict);
    }
    Ok(())
}

fn code_for_read(code: &str) -> &str {
    if code.starts_with("team.settings.") {
        "team.settings.read"
    } else if code.starts_with("team.members.") {
        "team.members.read"
    } else if code.starts_with("team.roles.") {
        "team.roles.read"
    } else {
        code
    }
}

fn allows(grants: &[String], code: &str) -> bool {
    grants.iter().any(|item| item == code) && grants.iter().any(|item| item == code_for_read(code))
}

fn delegated_codes<'a>(grants: &[String], codes: &'a [String]) -> Result<Vec<&'a str>, ApiError> {
    let values: BTreeSet<_> = codes.iter().map(String::as_str).collect();
    if values.len() != codes.len()
        || values.iter().any(|code| {
            !MANAGEMENT.contains(code)
                || !allows(grants, code)
                || !values.contains(code_for_read(code))
        })
    {
        return Err(ApiError::Forbidden);
    }
    Ok(values.into_iter().collect())
}

async fn membership(
    db: &mut SqliteConnection,
    org: &str,
    account: &str,
) -> Result<MemberRow, ApiError> {
    required_id(org)?;
    sqlx::query_as(
        "SELECT id, account_id, organization_id, display_name, owner, version
         FROM active_team_members WHERE organization_id = ? AND account_id = ?",
    )
    .bind(org)
    .bind(account)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::Forbidden)
}

async fn member_target(
    db: &mut SqliteConnection,
    org: &str,
    member: &str,
) -> Result<MemberRow, ApiError> {
    required_id(member)?;
    sqlx::query_as(
        "SELECT id, account_id, organization_id, display_name, owner, version
         FROM active_team_members WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(member)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::Forbidden)
}

async fn grants(db: &mut SqliteConnection, member: &str) -> Result<Vec<String>, ApiError> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT p.code FROM team_member_roles m
         JOIN team_role_permissions p ON p.role_id = m.role_id
         WHERE m.member_id = ? ORDER BY p.code",
    )
    .bind(member)
    .fetch_all(db)
    .await?)
}

async fn authorize(
    db: &mut SqliteConnection,
    org: &str,
    account: &str,
    code: &str,
) -> Result<(MemberRow, Vec<String>), ApiError> {
    let actor = membership(db, org, account).await?;
    let permissions = grants(db, &actor.id).await?;
    if !allows(&permissions, code) {
        return Err(ApiError::Forbidden);
    }
    Ok((actor, permissions))
}

async fn member_view(
    db: &mut SqliteConnection,
    MemberRow {
        id,
        account_id,
        organization_id,
        display_name,
        owner,
        version,
    }: MemberRow,
    actor: &MemberRow,
    actor_grants: &[String],
) -> Result<Member, ApiError> {
    let permissions = grants(db, &id).await?;
    let (role_ids, role_names) = sqlx::query_as::<_, (String, String)>(
        "SELECT r.id, r.name FROM team_member_roles m JOIN team_roles r ON r.id = m.role_id
         WHERE m.member_id = ? ORDER BY r.code",
    )
    .bind(&id)
    .fetch_all(db)
    .await?
    .into_iter()
    .unzip();
    let remove_permission = if actor.id == id {
        LEAVE
    } else {
        "team.members.remove"
    };
    let can_remove = !owner && allows(actor_grants, remove_permission);
    let can_assign_roles =
        !owner && actor.id != id && allows(actor_grants, "team.members.roles.assign");
    Ok(Member {
        id,
        account_id,
        organization_id,
        display_name,
        role: if owner { "owner" } else { "member" },
        status: "active",
        version,
        permissions,
        role_ids,
        role_names,
        can_remove,
        can_assign_roles,
    })
}

async fn select_team(db: &mut SqliteConnection, org: &str, account: &str) -> Result<(), ApiError> {
    sqlx::query(
        "INSERT INTO team_selections (account_id, organization_id) VALUES (?, ?)
         ON CONFLICT (account_id) DO UPDATE SET organization_id = excluded.organization_id",
    )
    .bind(account)
    .bind(org)
    .execute(db)
    .await?;
    Ok(())
}

async fn begin_write(
    state: &AppState,
    session: &Session,
) -> Result<Transaction<'static, Sqlite>, ApiError> {
    // Check session and role grants under the same SQLite writer lock as the mutation.
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    session.revalidate(&mut *tx).await?;
    Ok(tx)
}

async fn context(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session.account_id();
    let mut tx = state.db.begin().await?;
    let selected: Option<String> =
        sqlx::query_scalar("SELECT organization_id FROM team_selections WHERE account_id = ?")
            .bind(account)
            .fetch_optional(&mut *tx)
            .await?;
    let organizations: Vec<OrgRow> = sqlx::query_as(
        "SELECT o.id, o.name, o.owner_id FROM organizations o
         JOIN team_members m ON m.organization_id = o.id
         WHERE m.account_id = ? AND m.active = 1 ORDER BY o.id LIMIT 101",
    )
    .bind(account)
    .fetch_all(&mut *tx)
    .await?;
    if organizations.len() as i64 > MEMBERSHIPS_LIMIT {
        return Err(ApiError::Conflict);
    }
    let mut available = Vec::with_capacity(organizations.len());
    for (id, name, owner_account_id) in organizations {
        let actor = membership(&mut tx, &id, account).await?;
        let permissions = grants(&mut tx, &actor.id).await?;
        let user = member_view(&mut tx, actor.clone(), &actor, &permissions).await?;
        available.push(Team {
            id,
            name,
            owner_account_id,
            user,
        });
    }
    let current = selected
        .filter(|value| available.iter().any(|team| value == &team.id))
        .or_else(|| {
            available
                .iter()
                .find(|team| team.owner_account_id == account)
                .map(|team| team.id.clone())
        })
        .ok_or(ApiError::Forbidden)?;
    tx.commit().await?;
    Ok(ok(
        &headers,
        "team.context",
        serde_json::json!({"current": current, "available": available}),
    ))
}

async fn permissions(
    State(state): State<AppState>,
    session: Session,
    Path((org, subject)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let account = session.account_id();
    let mut tx = state.db.begin().await?;
    let actor = membership(&mut tx, &org, account).await?;
    if actor.id != subject {
        return Err(ApiError::Forbidden);
    }
    let permissions = grants(&mut tx, &actor.id).await?;
    tx.commit().await?;
    Ok(ok(
        &headers,
        "team.permissions",
        serde_json::json!({"permissions": permissions}),
    ))
}

async fn switch(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    membership(&mut tx, &command.organization_id, account).await?;
    select_team(&mut tx, &command.organization_id, account).await?;
    tx.commit().await?;
    Ok(crate::empty(&headers))
}

async fn rename(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let name = display_name(&command.name, 60)?;
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    authorize(
        &mut tx,
        &command.organization_id,
        account,
        "team.settings.update",
    )
    .await?;
    sqlx::query("UPDATE organizations SET name = ? WHERE id = ?")
        .bind(name)
        .bind(command.organization_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(crate::empty(&headers))
}

fn invitation_view(
    (id, organization_id, organization_name, account_id, version, expires_at): InvitationRow,
    status: String,
    now: i64,
) -> Invitation {
    let status = if status == "pending" && expires_at <= now {
        "expired".into()
    } else {
        status
    };
    Invitation {
        id,
        organization_id,
        organization_name,
        account_id,
        status,
        version,
        expires_at,
    }
}

fn timestamp() -> Result<i64, ApiError> {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| ApiError::Internal)?;
    i64::try_from(elapsed.as_secs()).map_err(|_| ApiError::Internal)
}

async fn invite(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let email = command.email.trim().to_ascii_lowercase();
    if email.len() > 254 || !email.contains('@') {
        return Err(ApiError::BadRequest);
    }
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    authorize(&mut tx, org, account, "team.members.invite").await?;
    let target: String =
        sqlx::query_scalar("SELECT id FROM accounts WHERE email = ? AND enabled = 1")
            .bind(email)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ApiError::BadRequest)?;
    let already_joined: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM team_members WHERE organization_id = ? AND account_id = ? AND active = 1)",
    )
    .bind(org)
    .bind(&target)
    .fetch_one(&mut *tx)
    .await?;
    if already_joined {
        return Err(ApiError::Conflict);
    }
    membership_capacity(&mut tx, &target).await?;

    let now = timestamp()?;
    sqlx::query(
        "INSERT INTO team_invitations (id, organization_id, account_id, status, expires_at)
         VALUES (?, ?, ?, 'pending', ?)
         ON CONFLICT (organization_id, account_id) DO UPDATE
         SET status = 'pending', expires_at = excluded.expires_at, version = team_invitations.version + 1
         WHERE team_invitations.status != 'pending' OR team_invitations.expires_at <= ?",
    )
    .bind(id())
    .bind(org)
    .bind(&target)
    .bind(now + INVITE_SECONDS)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let (row_id, org_id, name, target, row_version, expires_at, status) = sqlx::query_as::<
        _,
        (String, String, String, String, i64, i64, String),
    >(
        "SELECT i.id, i.organization_id, o.name, i.account_id, i.version, i.expires_at, i.status
             FROM team_invitations i JOIN organizations o ON o.id = i.organization_id
             WHERE i.organization_id = ? AND i.account_id = ?",
    )
    .bind(org)
    .bind(target)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(ok(
        &headers,
        "team.invitation",
        invitation_view(
            (row_id, org_id, name, target, row_version, expires_at),
            status,
            now,
        ),
    ))
}

async fn membership_capacity(db: &mut SqliteConnection, account: &str) -> Result<(), ApiError> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM team_members WHERE account_id = ? AND active = 1")
            .bind(account)
            .fetch_one(db)
            .await?;
    if count >= MEMBERSHIPS_LIMIT {
        return Err(ApiError::Conflict);
    }
    Ok(())
}

async fn resolve_invitation(
    State(state): State<AppState>,
    session: Session,
    Path(action): Path<String>,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let next = match action.as_str() {
        "accept" => "accepted",
        "reject" => "rejected",
        "revoke" => "revoked",
        _ => return Err(ApiError::BadRequest),
    };
    required_id(&command.invitation_id)?;
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let (org, target, status, current_version, expires): (String, String, String, i64, i64) =
        sqlx::query_as(
            "SELECT organization_id, account_id, status, version, expires_at
             FROM team_invitations WHERE id = ?",
        )
        .bind(&command.invitation_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::Forbidden)?;
    if action == "revoke" {
        authorize(&mut tx, &org, account, "team.members.invite").await?;
    } else if target != account {
        return Err(ApiError::Forbidden);
    }
    if status == next
        && command.version >= 1
        && command.version.checked_add(1) == Some(current_version)
    {
        return Ok(crate::empty(&headers));
    }
    version(command.version, current_version)?;
    if status != "pending" || expires <= timestamp()? {
        return Err(ApiError::Conflict);
    }
    if action == "accept" {
        let owner: String = sqlx::query_scalar("SELECT owner_id FROM organizations WHERE id = ?")
            .bind(&org)
            .fetch_one(&mut *tx)
            .await?;
        membership(&mut tx, &org, &owner).await?;
        membership_capacity(&mut tx, account).await?;
        let member: String = sqlx::query_scalar(
            "INSERT INTO team_members (id, organization_id, account_id) VALUES (?, ?, ?)
             ON CONFLICT (organization_id, account_id) DO UPDATE
             SET active = 1, version = team_members.version + 1
             WHERE team_members.active = 0 RETURNING id",
        )
        .bind(id())
        .bind(&org)
        .bind(account)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError::Conflict)?;
        let base: String = sqlx::query_scalar(
            "SELECT id FROM team_roles WHERE organization_id = ? AND code = 'member'",
        )
        .bind(&org)
        .fetch_one(&mut *tx)
        .await?;
        attach_role(&mut tx, &org, &member, &base).await?;
    }
    sqlx::query("UPDATE team_invitations SET status = ?, version = version + 1 WHERE id = ?")
        .bind(next)
        .bind(command.invitation_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(crate::empty(&headers))
}

async fn invitations(
    State(state): State<AppState>,
    session: Session,
    Query(page): Query<Page>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (limit, offset) = page.bounds()?;
    let account = session.account_id();
    let mut tx = state.db.begin().await?;
    let org = page.organization_id.as_deref();
    if let Some(org) = org {
        authorize(&mut tx, org, account, "team.members.invite").await?;
    }
    let now = timestamp()?;
    let rows = sqlx::query_as::<_, (String, String, String, String, i64, i64, String)>(
        "SELECT i.id, i.organization_id, o.name, i.account_id, i.version, i.expires_at, i.status
         FROM team_invitations i JOIN organizations o ON o.id = i.organization_id
         WHERE ((? IS NULL AND i.account_id = ?) OR i.organization_id = ?)
         ORDER BY i.id LIMIT ? OFFSET ?",
    )
    .bind(org)
    .bind(account)
    .bind(org)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM team_invitations
         WHERE ((? IS NULL AND account_id = ?) OR organization_id = ?)",
    )
    .bind(org)
    .bind(account)
    .bind(org)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let entries: Vec<_> = rows
        .into_iter()
        .map(|(id, org, name, account, version, expires, status)| {
            invitation_view((id, org, name, account, version, expires), status, now)
        })
        .collect();
    Ok(ok(
        &headers,
        "team.invitations",
        serde_json::json!({"items": entries, "total": total}),
    ))
}

async fn members(
    State(state): State<AppState>,
    session: Session,
    Query(page): Query<Page>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let org = page.organization()?;
    let (limit, offset) = page.bounds()?;
    let account = session.account_id();
    let mut tx = state.db.begin().await?;
    let (actor, grants) = authorize(&mut tx, org, account, "team.members.read").await?;
    let rows = sqlx::query_as::<_, MemberRow>(
        "SELECT id, account_id, organization_id, display_name, owner, version
         FROM active_team_members WHERE organization_id = ? ORDER BY id LIMIT ? OFFSET ?",
    )
    .bind(org)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    let total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM active_team_members WHERE organization_id = ?")
            .bind(org)
            .fetch_one(&mut *tx)
            .await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        entries.push(member_view(&mut tx, row, &actor, &grants).await?);
    }
    tx.commit().await?;
    Ok(ok(
        &headers,
        "team.members",
        serde_json::json!({"items": entries, "total": total}),
    ))
}

async fn remove(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let actor = membership(&mut tx, org, account).await?;
    let member = member_target(&mut tx, org, &command.member_id).await?;
    let action = if actor.id == member.id {
        LEAVE
    } else {
        "team.members.remove"
    };
    if member.owner || !allows(&grants(&mut tx, &actor.id).await?, action) {
        return Err(ApiError::Forbidden);
    }
    version(command.version, member.version)?;
    sqlx::query("DELETE FROM team_member_roles WHERE member_id = ?")
        .bind(&member.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE team_members SET active = 0, version = version + 1 WHERE id = ?")
        .bind(&member.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM team_selections WHERE account_id = ? AND organization_id = ?")
        .bind(&member.account_id)
        .bind(org)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(crate::empty(&headers))
}

async fn rename_member(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let nickname = display_name(&command.nickname, 64)?;
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    authorize(&mut tx, org, account, "team.members.nickname.update").await?;
    let member = member_target(&mut tx, org, &command.member_id).await?;
    version(command.version, member.version)?;
    sqlx::query("UPDATE team_members SET nickname = ?, version = version + 1 WHERE id = ?")
        .bind(nickname)
        .bind(member.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(crate::empty(&headers))
}

async fn attach_role(
    db: &mut SqliteConnection,
    org: &str,
    member: &str,
    role: &str,
) -> Result<(), ApiError> {
    sqlx::query(
        "INSERT INTO team_member_roles (organization_id, member_id, role_id) VALUES (?, ?, ?)",
    )
    .bind(org)
    .bind(member)
    .bind(role)
    .execute(db)
    .await?;
    Ok(())
}

async fn insert_role(
    db: &mut SqliteConnection,
    org: &str,
    code: &str,
    name: &str,
    protected: bool,
    permissions: &[&str],
) -> Result<String, ApiError> {
    let role = id();
    sqlx::query(
        "INSERT INTO team_roles (id, organization_id, code, name, protected)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&role)
    .bind(org)
    .bind(code)
    .bind(name)
    .bind(protected)
    .execute(&mut *db)
    .await?;
    insert_permissions(db, &role, permissions).await?;
    Ok(role)
}

async fn insert_permissions(
    db: &mut SqliteConnection,
    role: &str,
    permissions: &[&str],
) -> Result<(), ApiError> {
    for permission in permissions {
        sqlx::query("INSERT INTO team_role_permissions (role_id, code) VALUES (?, ?)")
            .bind(role)
            .bind(permission)
            .execute(&mut *db)
            .await?;
    }
    Ok(())
}

async fn role_codes(db: &mut SqliteConnection, role: &str) -> Result<Vec<String>, ApiError> {
    Ok(
        sqlx::query_scalar(
            "SELECT code FROM team_role_permissions WHERE role_id = ? ORDER BY code",
        )
        .bind(role)
        .fetch_all(db)
        .await?,
    )
}

async fn role_target(
    db: &mut SqliteConnection,
    org: &str,
    role: &str,
) -> Result<RoleRow, ApiError> {
    required_id(role)?;
    sqlx::query_as(
        "SELECT id, code, name, protected, version
         FROM team_roles WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(role)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::Forbidden)
}

async fn custom_member_roles(
    db: &mut SqliteConnection,
    member: &str,
) -> Result<BTreeSet<String>, ApiError> {
    let roles: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM team_roles r JOIN team_member_roles m ON m.role_id = r.id
         WHERE m.member_id = ? AND r.protected = 0",
    )
    .bind(member)
    .fetch_all(db)
    .await?;
    Ok(roles.into_iter().collect())
}

async fn may_manage(
    db: &mut SqliteConnection,
    actor: &MemberRow,
    actor_permissions: &[String],
    role: &RoleRow,
    permissions: &[String],
) -> Result<bool, ApiError> {
    if role.protected || delegated_codes(actor_permissions, permissions).is_err() {
        return Ok(false);
    }
    let used_by_actor = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM team_member_roles WHERE member_id = ? AND role_id = ?)",
    )
    .bind(&actor.id)
    .bind(&role.id)
    .fetch_one(db)
    .await?;
    Ok(!used_by_actor)
}

async fn roles(
    State(state): State<AppState>,
    session: Session,
    Query(page): Query<Page>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let org = page.organization()?;
    let (limit, offset) = page.bounds()?;
    let account = session.account_id();
    let mut tx = state.db.begin().await?;
    let (actor, grants) = authorize(&mut tx, org, account, "team.roles.read").await?;
    let rows: Vec<RoleRow> = sqlx::query_as(
        "SELECT id, code, name, protected, version FROM team_roles
         WHERE organization_id = ? ORDER BY code LIMIT ? OFFSET ?",
    )
    .bind(org)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    let total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM team_roles WHERE organization_id = ?")
            .bind(org)
            .fetch_one(&mut *tx)
            .await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        let permissions = role_codes(&mut tx, &row.id).await?;
        let can_manage = (allows(&grants, "team.roles.permissions.update")
            || allows(&grants, "team.roles.delete"))
            && may_manage(&mut tx, &actor, &grants, &row, &permissions).await?;
        let RoleRow {
            id,
            code,
            name,
            protected,
            version,
        } = row;
        entries.push(Role {
            id,
            organization_id: org.to_owned(),
            code,
            name,
            protected,
            version,
            permissions,
            can_manage,
        });
    }
    tx.commit().await?;
    Ok(ok(
        &headers,
        "team.roles",
        serde_json::json!({"items": entries, "total": total}),
    ))
}

async fn create_role(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let name = display_name(&command.name, 60)?;
    let role_code = command.code.trim();
    let mut bytes = role_code.bytes();
    if role_code.len() > 64
        || matches!(role_code, "owner" | "member")
        || !bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        || !bytes.all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
        })
    {
        return Err(ApiError::BadRequest);
    }
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let (_, grants) = authorize(&mut tx, org, account, "team.roles.create").await?;
    if !command.codes.is_empty() && !allows(&grants, "team.roles.permissions.update") {
        return Err(ApiError::Forbidden);
    }
    let permissions = delegated_codes(&grants, &command.codes)?;
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM team_roles WHERE organization_id = ?")
            .bind(org)
            .fetch_one(&mut *tx)
            .await?;
    if count >= ROLES_LIMIT {
        return Err(ApiError::Conflict);
    }
    insert_role(&mut tx, org, role_code, name, false, &permissions).await?;
    tx.commit().await?;
    Ok(crate::empty(&headers))
}

async fn update_role(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let name = display_name(&command.name, 60)?;
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let (actor, grants) = authorize(&mut tx, org, account, "team.roles.permissions.update").await?;
    let role = role_target(&mut tx, org, &command.role_id).await?;
    let current = role_codes(&mut tx, &role.id).await?;
    if !may_manage(&mut tx, &actor, &grants, &role, &current).await? {
        return Err(ApiError::Forbidden);
    }
    version(command.version, role.version)?;
    let permissions = delegated_codes(&grants, &command.codes)?;
    sqlx::query("DELETE FROM team_role_permissions WHERE role_id = ?")
        .bind(&role.id)
        .execute(&mut *tx)
        .await?;
    insert_permissions(&mut tx, &role.id, &permissions).await?;
    sqlx::query("UPDATE team_roles SET name = ?, version = version + 1 WHERE id = ?")
        .bind(name)
        .bind(&role.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(crate::empty(&headers))
}

async fn delete_role(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let (actor, grants) = authorize(&mut tx, org, account, "team.roles.delete").await?;
    let role = role_target(&mut tx, org, &command.role_id).await?;
    let permissions = role_codes(&mut tx, &role.id).await?;
    if !may_manage(&mut tx, &actor, &grants, &role, &permissions).await? {
        return Err(ApiError::Forbidden);
    }
    version(command.version, role.version)?;
    // Role deletion revokes bound grants and advances affected member versions together.
    sqlx::query(
        "UPDATE team_members SET version = version + 1
         WHERE id IN (SELECT member_id FROM team_member_roles WHERE role_id = ?)",
    )
    .bind(&role.id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM team_roles WHERE id = ?")
        .bind(role.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(crate::empty(&headers))
}

async fn assign_roles(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let count = command.role_ids.len();
    if count > ROLES_LIMIT as usize {
        return Err(ApiError::BadRequest);
    }
    let requests: BTreeSet<_> = command.role_ids.into_iter().collect();
    if requests.len() != count {
        return Err(ApiError::BadRequest);
    }
    let mut tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let (actor, grants) = authorize(&mut tx, org, account, "team.members.roles.assign").await?;
    let member = member_target(&mut tx, org, &command.member_id).await?;
    if member.owner || member.id == actor.id {
        return Err(ApiError::Forbidden);
    }
    version(command.version, member.version)?;
    let mut requested = BTreeSet::new();
    for request in requests {
        let role = role_target(&mut tx, org, &request).await?;
        if role.code == "member" {
            continue;
        }
        if role.protected {
            return Err(ApiError::Forbidden);
        }
        requested.insert(request);
    }
    let previous = custom_member_roles(&mut tx, &member.id).await?;
    for role in previous.symmetric_difference(&requested) {
        let permissions = role_codes(&mut tx, role).await?;
        delegated_codes(&grants, &permissions)?;
    }
    for role in previous.difference(&requested) {
        sqlx::query("DELETE FROM team_member_roles WHERE member_id = ? AND role_id = ?")
            .bind(&member.id)
            .bind(role)
            .execute(&mut *tx)
            .await?;
    }
    for role in requested.difference(&previous) {
        attach_role(&mut tx, org, &member.id, role).await?;
    }
    sqlx::query("UPDATE team_members SET version = version + 1 WHERE id = ?")
        .bind(member.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(crate::empty(&headers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ownership_alone_does_not_grant_permissions_or_allow_foreign_roles() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("open isolated team database");
        crate::migrate(&db).await.expect("migrate team fixtures");
        let mut tx = db.begin().await.expect("begin fixture transaction");
        for name in ["alpha", "beta"] {
            sqlx::query(
                "INSERT INTO accounts (id, username, email, display_name, password_hash)
                 VALUES (?, ?, ? || '@example.invalid', ?, 'fixture')",
            )
            .bind(name)
            .bind(name)
            .bind(name)
            .bind(name)
            .execute(&mut *tx)
            .await
            .expect("create fixture account");
            create_personal_team(&mut tx, name, name)
                .await
                .expect("create fixture team");
        }
        let org = personal_id_in_transaction(&mut tx, "alpha").await;
        let other_org = personal_id_in_transaction(&mut tx, "beta").await;

        let (owner, _) = authorize(&mut tx, &org, "alpha", "team.members.read")
            .await
            .expect("owner role grants member reads");
        let foreign_role: String = sqlx::query_scalar(
            "SELECT id FROM team_roles WHERE organization_id = ? AND code = 'owner'",
        )
        .bind(other_org)
        .fetch_one(&mut *tx)
        .await
        .expect("fetch another team's owner role");
        assert!(
            attach_role(&mut tx, &org, &owner.id, &foreign_role)
                .await
                .is_err()
        );

        sqlx::query("DELETE FROM team_member_roles WHERE member_id = ?")
            .bind(owner.id)
            .execute(&mut *tx)
            .await
            .expect("remove owner's role for the fixture");
        assert_eq!(
            authorize(&mut tx, &org, "alpha", "team.members.read")
                .await
                .unwrap_err(),
            ApiError::Forbidden,
            "ownership metadata cannot bypass a missing role grant"
        );
    }

    async fn personal_id_in_transaction(db: &mut SqliteConnection, owner: &str) -> String {
        sqlx::query_scalar("SELECT id FROM organizations WHERE owner_id = ?")
            .bind(owner)
            .fetch_one(db)
            .await
            .expect("find fixture organization")
    }
}
