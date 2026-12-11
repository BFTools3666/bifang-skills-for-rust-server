//! Team membership and role checks scoped to the persisted organization.

use std::collections::BTreeSet;

use axum::extract::{Path, Query, State};
use axum::http::Uri;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Order, Query as Sql, SelectStatement};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, DatabaseTransaction,
    EntityTrait, JoinType, PaginatorTrait, QueryFilter, QueryOrder, QueryResult, QuerySelect,
    TransactionTrait, TryGetable,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::account::Session;
use crate::entity::{
    accounts, active_team_members, organizations, team_invitations, team_member_roles,
    team_members, team_role_permissions, team_roles, team_selections,
};
use crate::{ApiError, AppState, begin_immediate, ok};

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
const MEMBERSHIPS_LIMIT: u64 = 100;
const ROLES_LIMIT: u64 = 100;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrgProfile {
    id: String,
    name: String,
    owner_id: String,
    is_default: bool,
}

type InvitationRow = (String, String, String, String, i64, i64);
type MemberRow = active_team_members::Model;
type RoleRow = team_roles::Model;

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
    page_size: Option<i64>,
}

impl Page {
    /// Returns `(page, page_size, offset)`; `pageSize` defaults to 20 and is capped at 100.
    fn bounds(&self) -> Result<(i64, i64, i64), ApiError> {
        let page = self.page.unwrap_or(1);
        let size = self.page_size.unwrap_or(20);
        if !(1..=1_000_000).contains(&page) || !(1..=100).contains(&size) {
            return Err(ApiError::BadRequest);
        }
        Ok((page, size, (page - 1) * size))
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
    tx: &DatabaseTransaction,
    account_id: &str,
    display_name: &str,
) -> Result<(), ApiError> {
    let org = id();
    let name: String = display_name.chars().take(60).collect();
    organizations::Entity::insert(organizations::ActiveModel {
        id: Set(org.clone()),
        name: Set(name),
        owner_id: Set(account_id.to_owned()),
    })
    .exec_without_returning(tx)
    .await?;
    let owner_role = insert_role(tx, &org, "owner", "Owner", true, MANAGEMENT).await?;
    insert_role(tx, &org, "member", "Member", true, &[LEAVE]).await?;
    let member = id();
    team_members::Entity::insert(team_members::ActiveModel {
        id: Set(member.clone()),
        organization_id: Set(org.clone()),
        account_id: Set(account_id.to_owned()),
        ..Default::default()
    })
    .exec_without_returning(tx)
    .await?;
    attach_role(tx, &org, &member, &owner_role).await?;
    select_team(tx, &org, account_id).await
}

pub(crate) async fn personal_team(
    db: &DatabaseConnection,
    account_id: &str,
) -> Result<Option<OrgProfile>, ApiError> {
    let owner = organizations::Entity::find()
        .filter(organizations::Column::OwnerId.eq(account_id))
        .one(db)
        .await?;
    Ok(owner.map(|org| OrgProfile {
        id: org.id,
        name: org.name,
        owner_id: org.owner_id,
        is_default: true,
    }))
}

/// Reads the columns of a joined query in their selected order.
async fn rows<T>(
    db: &impl ConnectionTrait,
    query: &SelectStatement,
    read: impl Fn(&QueryResult) -> Result<T, sea_orm::DbErr>,
) -> Result<Vec<T>, ApiError> {
    let rows = db.query_all(query).await?;
    Ok(rows.iter().map(read).collect::<Result<_, _>>()?)
}

fn column<T: TryGetable>(row: &QueryResult, index: usize) -> Result<T, sea_orm::DbErr> {
    row.try_get_by_index(index)
}

fn page_total(total: u64) -> Result<i64, ApiError> {
    i64::try_from(total).map_err(|_| ApiError::Internal)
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
    db: &impl ConnectionTrait,
    org: &str,
    account: &str,
) -> Result<MemberRow, ApiError> {
    required_id(org)?;
    active_team_members::Entity::find()
        .filter(active_team_members::Column::OrganizationId.eq(org))
        .filter(active_team_members::Column::AccountId.eq(account))
        .one(db)
        .await?
        .ok_or(ApiError::Forbidden)
}

async fn member_target(
    db: &impl ConnectionTrait,
    org: &str,
    member: &str,
) -> Result<MemberRow, ApiError> {
    required_id(member)?;
    active_team_members::Entity::find()
        .filter(active_team_members::Column::OrganizationId.eq(org))
        .filter(active_team_members::Column::Id.eq(member))
        .one(db)
        .await?
        .ok_or(ApiError::Forbidden)
}

async fn grants(db: &impl ConnectionTrait, member: &str) -> Result<Vec<String>, ApiError> {
    use team_role_permissions::{Column as Permission, Entity as Permissions};

    let query = Sql::select()
        .distinct()
        .column((Permissions, Permission::Code))
        .from(team_member_roles::Entity)
        .inner_join(
            Permissions,
            Expr::col((Permissions, Permission::RoleId))
                .equals((team_member_roles::Entity, team_member_roles::Column::RoleId)),
        )
        .and_where(team_member_roles::Column::MemberId.eq(member))
        .order_by((Permissions, Permission::Code), Order::Asc)
        .to_owned();
    rows(db, &query, |row| column(row, 0)).await
}

async fn authorize(
    db: &impl ConnectionTrait,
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
    db: &impl ConnectionTrait,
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
    let query = Sql::select()
        .columns([
            (team_roles::Entity, team_roles::Column::Id),
            (team_roles::Entity, team_roles::Column::Name),
        ])
        .from(team_member_roles::Entity)
        .inner_join(
            team_roles::Entity,
            Expr::col((team_roles::Entity, team_roles::Column::Id))
                .equals((team_member_roles::Entity, team_member_roles::Column::RoleId)),
        )
        .and_where(team_member_roles::Column::MemberId.eq(id.as_str()))
        .order_by((team_roles::Entity, team_roles::Column::Code), Order::Asc)
        .to_owned();
    let (role_ids, role_names) = rows(db, &query, |row| Ok((column(row, 0)?, column(row, 1)?)))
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

async fn select_team(db: &impl ConnectionTrait, org: &str, account: &str) -> Result<(), ApiError> {
    team_selections::Entity::insert(team_selections::ActiveModel {
        account_id: Set(account.to_owned()),
        organization_id: Set(org.to_owned()),
    })
    .on_conflict(
        OnConflict::column(team_selections::Column::AccountId)
            .update_column(team_selections::Column::OrganizationId)
            .to_owned(),
    )
    .exec_without_returning(db)
    .await?;
    Ok(())
}

async fn begin_write(state: &AppState, session: &Session) -> Result<DatabaseTransaction, ApiError> {
    // Check session and role grants under the same SQLite writer lock as the mutation.
    let tx = begin_immediate(&state.db).await?;
    session.revalidate(&tx).await?;
    Ok(tx)
}

async fn context(State(state): State<AppState>, session: Session) -> Result<Response, ApiError> {
    let account = session.account_id();
    let tx = state.db.begin().await?;
    let selected = team_selections::Entity::find_by_id(account)
        .one(&tx)
        .await?
        .map(|selection| selection.organization_id);
    let organizations = organizations::Entity::find()
        .join_rev(
            JoinType::InnerJoin,
            team_members::Entity::belongs_to(organizations::Entity)
                .from(team_members::Column::OrganizationId)
                .to(organizations::Column::Id)
                .into(),
        )
        .filter(team_members::Column::AccountId.eq(account))
        .filter(team_members::Column::Active.eq(true))
        .order_by_asc(organizations::Column::Id)
        .limit(MEMBERSHIPS_LIMIT + 1)
        .all(&tx)
        .await?;
    if organizations.len() as u64 > MEMBERSHIPS_LIMIT {
        return Err(ApiError::Conflict);
    }
    let mut available = Vec::with_capacity(organizations.len());
    for organizations::Model {
        id,
        name,
        owner_id: owner_account_id,
    } in organizations
    {
        let actor = membership(&tx, &id, account).await?;
        let permissions = grants(&tx, &actor.id).await?;
        let user = member_view(&tx, actor.clone(), &actor, &permissions).await?;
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
        serde_json::json!({"current": current, "available": available}),
    ))
}

async fn permissions(
    State(state): State<AppState>,
    session: Session,
    Path((org, subject)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let account = session.account_id();
    let tx = state.db.begin().await?;
    let actor = membership(&tx, &org, account).await?;
    if actor.id != subject {
        return Err(ApiError::Forbidden);
    }
    let permissions = grants(&tx, &actor.id).await?;
    tx.commit().await?;
    Ok(ok(serde_json::json!({"permissions": permissions})))
}

async fn switch(
    State(state): State<AppState>,
    session: Session,
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    membership(&tx, &command.organization_id, account).await?;
    select_team(&tx, &command.organization_id, account).await?;
    tx.commit().await?;
    Ok(crate::no_content())
}

async fn rename(
    State(state): State<AppState>,
    session: Session,
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
    let name = display_name(&command.name, 60)?;
    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    authorize(
        &tx,
        &command.organization_id,
        account,
        "team.settings.update",
    )
    .await?;
    organizations::Entity::update_many()
        .col_expr(organizations::Column::Name, Expr::value(name))
        .filter(organizations::Column::Id.eq(command.organization_id))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(crate::no_content())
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

/// Invitations joined with their team name, as `invitation_view` reads them.
fn invitation_query() -> SelectStatement {
    use team_invitations::{Column as Invitation, Entity as Invitations};

    Sql::select()
        .columns([
            (Invitations, Invitation::Id),
            (Invitations, Invitation::OrganizationId),
        ])
        .column((organizations::Entity, organizations::Column::Name))
        .columns([
            (Invitations, Invitation::AccountId),
            (Invitations, Invitation::Version),
            (Invitations, Invitation::ExpiresAt),
            (Invitations, Invitation::Status),
        ])
        .from(Invitations)
        .inner_join(
            organizations::Entity,
            Expr::col((organizations::Entity, organizations::Column::Id))
                .equals((Invitations, Invitation::OrganizationId)),
        )
        .to_owned()
}

fn read_invitation(row: &QueryResult) -> Result<(InvitationRow, String), sea_orm::DbErr> {
    Ok((
        (
            column(row, 0)?,
            column(row, 1)?,
            column(row, 2)?,
            column(row, 3)?,
            column(row, 4)?,
            column(row, 5)?,
        ),
        column(row, 6)?,
    ))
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
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
    let email = command.email.trim().to_ascii_lowercase();
    if email.len() > 254 || !email.contains('@') {
        return Err(ApiError::BadRequest);
    }
    use team_invitations::Column as Invitation;

    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    authorize(&tx, org, account, "team.members.invite").await?;
    let target = accounts::Entity::find()
        .select_only()
        .column(accounts::Column::Id)
        .filter(accounts::Column::Email.eq(email))
        .filter(accounts::Column::Enabled.eq(true))
        .into_tuple::<String>()
        .one(&tx)
        .await?
        .ok_or(ApiError::BadRequest)?;
    let already_joined = team_members::Entity::find()
        .filter(team_members::Column::OrganizationId.eq(org.as_str()))
        .filter(team_members::Column::AccountId.eq(target.as_str()))
        .filter(team_members::Column::Active.eq(true))
        .count(&tx)
        .await?
        > 0;
    if already_joined {
        return Err(ApiError::Conflict);
    }
    membership_capacity(&tx, &target).await?;

    let now = timestamp()?;
    let stored = |column: Invitation| Expr::col((team_invitations::Entity, column));
    // Reopen a finished or expired invitation; keep a pending one unchanged.
    let reopen = OnConflict::columns([Invitation::OrganizationId, Invitation::AccountId])
        .value(Invitation::Status, Expr::val("pending"))
        .update_column(Invitation::ExpiresAt)
        .value(Invitation::Version, stored(Invitation::Version).add(1))
        .action_and_where(
            stored(Invitation::Status)
                .ne("pending")
                .or(stored(Invitation::ExpiresAt).lte(now)),
        )
        .to_owned();
    team_invitations::Entity::insert(team_invitations::ActiveModel {
        id: Set(id()),
        organization_id: Set(org.clone()),
        account_id: Set(target.clone()),
        status: Set("pending".to_owned()),
        expires_at: Set(now + INVITE_SECONDS),
        ..Default::default()
    })
    .on_conflict(reopen)
    .exec_without_returning(&tx)
    .await?;
    let query = invitation_query()
        .and_where(Invitation::OrganizationId.eq(org.as_str()))
        .and_where(Invitation::AccountId.eq(target))
        .to_owned();
    let (row, status) = rows(&tx, &query, read_invitation)
        .await?
        .into_iter()
        .next()
        .ok_or(ApiError::Internal)?;
    tx.commit().await?;
    Ok(ok(invitation_view(row, status, now)))
}

async fn membership_capacity(db: &impl ConnectionTrait, account: &str) -> Result<(), ApiError> {
    let count = team_members::Entity::find()
        .filter(team_members::Column::AccountId.eq(account))
        .filter(team_members::Column::Active.eq(true))
        .count(db)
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
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
    let next = match action.as_str() {
        "accept" => "accepted",
        "reject" => "rejected",
        "revoke" => "revoked",
        _ => return Err(ApiError::BadRequest),
    };
    required_id(&command.invitation_id)?;
    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let team_invitations::Model {
        organization_id: org,
        account_id: target,
        status,
        version: current_version,
        expires_at: expires,
        ..
    } = team_invitations::Entity::find_by_id(command.invitation_id.as_str())
        .one(&tx)
        .await?
        .ok_or(ApiError::Forbidden)?;
    if action == "revoke" {
        authorize(&tx, &org, account, "team.members.invite").await?;
    } else if target != account {
        return Err(ApiError::Forbidden);
    }
    if status == next
        && command.version >= 1
        && command.version.checked_add(1) == Some(current_version)
    {
        return Ok(crate::no_content());
    }
    version(command.version, current_version)?;
    if status != "pending" || expires <= timestamp()? {
        return Err(ApiError::Conflict);
    }
    if action == "accept" {
        let owner = organizations::Entity::find_by_id(org.as_str())
            .one(&tx)
            .await?
            .ok_or(ApiError::Internal)?
            .owner_id;
        membership(&tx, &org, &owner).await?;
        membership_capacity(&tx, account).await?;
        let rejoin = OnConflict::columns([
            team_members::Column::OrganizationId,
            team_members::Column::AccountId,
        ])
        .value(team_members::Column::Active, Expr::val(true))
        .value(
            team_members::Column::Version,
            Expr::col((team_members::Entity, team_members::Column::Version)).add(1),
        )
        .action_and_where(Expr::col((team_members::Entity, team_members::Column::Active)).eq(false))
        .to_owned();
        let joined = team_members::Entity::insert(team_members::ActiveModel {
            id: Set(id()),
            organization_id: Set(org.clone()),
            account_id: Set(account.to_owned()),
            ..Default::default()
        })
        .on_conflict(rejoin)
        .exec_without_returning(&tx)
        .await?;
        if joined == 0 {
            return Err(ApiError::Conflict);
        }
        let member = team_members::Entity::find()
            .filter(team_members::Column::OrganizationId.eq(org.as_str()))
            .filter(team_members::Column::AccountId.eq(account))
            .one(&tx)
            .await?
            .ok_or(ApiError::Internal)?
            .id;
        let base = team_roles::Entity::find()
            .select_only()
            .column(team_roles::Column::Id)
            .filter(team_roles::Column::OrganizationId.eq(org.as_str()))
            .filter(team_roles::Column::Code.eq("member"))
            .into_tuple::<String>()
            .one(&tx)
            .await?
            .ok_or(ApiError::Internal)?;
        attach_role(&tx, &org, &member, &base).await?;
    }
    team_invitations::Entity::update_many()
        .col_expr(team_invitations::Column::Status, Expr::value(next))
        .col_expr(
            team_invitations::Column::Version,
            Expr::col(team_invitations::Column::Version).add(1),
        )
        .filter(team_invitations::Column::Id.eq(command.invitation_id))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(crate::no_content())
}

async fn invitations(
    State(state): State<AppState>,
    session: Session,
    Query(page): Query<Page>,
    uri: Uri,
) -> Result<Response, ApiError> {
    let (number, limit, offset) = page.bounds()?;
    let account = session.account_id();
    let tx = state.db.begin().await?;
    let org = page.organization_id.as_deref();
    if let Some(org) = org {
        authorize(&tx, org, account, "team.members.invite").await?;
    }
    let now = timestamp()?;
    // A team's invitations for its managers, otherwise the caller's own invitations.
    let visible = match org {
        Some(org) => team_invitations::Column::OrganizationId.eq(org),
        None => team_invitations::Column::AccountId.eq(account),
    };
    let query = invitation_query()
        .and_where(visible.clone())
        .order_by(
            (team_invitations::Entity, team_invitations::Column::Id),
            Order::Asc,
        )
        .limit(limit as u64)
        .offset(offset as u64)
        .to_owned();
    let entries = rows(&tx, &query, read_invitation).await?;
    let total = team_invitations::Entity::find()
        .filter(visible)
        .count(&tx)
        .await?;
    tx.commit().await?;
    let entries: Vec<_> = entries
        .into_iter()
        .map(|(row, status)| invitation_view(row, status, now))
        .collect();
    Ok(crate::page(
        &uri,
        number,
        limit,
        page_total(total)?,
        entries,
    ))
}

async fn members(
    State(state): State<AppState>,
    session: Session,
    Query(page): Query<Page>,
    uri: Uri,
) -> Result<Response, ApiError> {
    let org = page.organization()?;
    let (number, limit, offset) = page.bounds()?;
    let account = session.account_id();
    let tx = state.db.begin().await?;
    let (actor, grants) = authorize(&tx, org, account, "team.members.read").await?;
    let in_team = active_team_members::Entity::find()
        .filter(active_team_members::Column::OrganizationId.eq(org));
    let rows = in_team
        .clone()
        .order_by_asc(active_team_members::Column::Id)
        .limit(limit as u64)
        .offset(offset as u64)
        .all(&tx)
        .await?;
    let total = in_team.count(&tx).await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        entries.push(member_view(&tx, row, &actor, &grants).await?);
    }
    tx.commit().await?;
    Ok(crate::page(
        &uri,
        number,
        limit,
        page_total(total)?,
        entries,
    ))
}

async fn remove(
    State(state): State<AppState>,
    session: Session,
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let actor = membership(&tx, org, account).await?;
    let member = member_target(&tx, org, &command.member_id).await?;
    let action = if actor.id == member.id {
        LEAVE
    } else {
        "team.members.remove"
    };
    if member.owner || !allows(&grants(&tx, &actor.id).await?, action) {
        return Err(ApiError::Forbidden);
    }
    version(command.version, member.version)?;
    team_member_roles::Entity::delete_many()
        .filter(team_member_roles::Column::MemberId.eq(member.id.as_str()))
        .exec(&tx)
        .await?;
    team_members::Entity::update_many()
        .col_expr(team_members::Column::Active, Expr::value(false))
        .col_expr(
            team_members::Column::Version,
            next_version(team_members::Column::Version),
        )
        .filter(team_members::Column::Id.eq(member.id.as_str()))
        .exec(&tx)
        .await?;
    team_selections::Entity::delete_many()
        .filter(team_selections::Column::AccountId.eq(member.account_id.as_str()))
        .filter(team_selections::Column::OrganizationId.eq(org.as_str()))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(crate::no_content())
}

async fn rename_member(
    State(state): State<AppState>,
    session: Session,
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
    let nickname = display_name(&command.nickname, 64)?;
    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    authorize(&tx, org, account, "team.members.nickname.update").await?;
    let member = member_target(&tx, org, &command.member_id).await?;
    version(command.version, member.version)?;
    team_members::Entity::update_many()
        .col_expr(team_members::Column::Nickname, Expr::value(nickname))
        .col_expr(
            team_members::Column::Version,
            next_version(team_members::Column::Version),
        )
        .filter(team_members::Column::Id.eq(member.id))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(crate::no_content())
}

fn next_version<C: sea_orm::ColumnTrait>(column: C) -> Expr {
    Expr::col(column).add(1)
}

async fn attach_role(
    db: &impl ConnectionTrait,
    org: &str,
    member: &str,
    role: &str,
) -> Result<(), ApiError> {
    team_member_roles::Entity::insert(team_member_roles::ActiveModel {
        organization_id: Set(org.to_owned()),
        member_id: Set(member.to_owned()),
        role_id: Set(role.to_owned()),
    })
    .exec_without_returning(db)
    .await?;
    Ok(())
}

async fn insert_role(
    db: &impl ConnectionTrait,
    org: &str,
    code: &str,
    name: &str,
    protected: bool,
    permissions: &[&str],
) -> Result<String, ApiError> {
    let role = id();
    team_roles::Entity::insert(team_roles::ActiveModel {
        id: Set(role.clone()),
        organization_id: Set(org.to_owned()),
        code: Set(code.to_owned()),
        name: Set(name.to_owned()),
        protected: Set(protected),
        ..Default::default()
    })
    .exec_without_returning(db)
    .await?;
    insert_permissions(db, &role, permissions).await?;
    Ok(role)
}

async fn insert_permissions(
    db: &impl ConnectionTrait,
    role: &str,
    permissions: &[&str],
) -> Result<(), ApiError> {
    if permissions.is_empty() {
        return Ok(());
    }
    team_role_permissions::Entity::insert_many(permissions.iter().map(|code| {
        team_role_permissions::ActiveModel {
            role_id: Set(role.to_owned()),
            code: Set((*code).to_owned()),
        }
    }))
    .exec_without_returning(db)
    .await?;
    Ok(())
}

async fn role_codes(db: &impl ConnectionTrait, role: &str) -> Result<Vec<String>, ApiError> {
    Ok(team_role_permissions::Entity::find()
        .select_only()
        .column(team_role_permissions::Column::Code)
        .filter(team_role_permissions::Column::RoleId.eq(role))
        .order_by_asc(team_role_permissions::Column::Code)
        .into_tuple()
        .all(db)
        .await?)
}

async fn role_target(
    db: &impl ConnectionTrait,
    org: &str,
    role: &str,
) -> Result<RoleRow, ApiError> {
    required_id(role)?;
    team_roles::Entity::find()
        .filter(team_roles::Column::OrganizationId.eq(org))
        .filter(team_roles::Column::Id.eq(role))
        .one(db)
        .await?
        .ok_or(ApiError::Forbidden)
}

async fn custom_member_roles(
    db: &impl ConnectionTrait,
    member: &str,
) -> Result<BTreeSet<String>, ApiError> {
    let query = Sql::select()
        .column((team_roles::Entity, team_roles::Column::Id))
        .from(team_roles::Entity)
        .inner_join(
            team_member_roles::Entity,
            Expr::col((team_member_roles::Entity, team_member_roles::Column::RoleId))
                .equals((team_roles::Entity, team_roles::Column::Id)),
        )
        .and_where(team_member_roles::Column::MemberId.eq(member))
        .and_where(team_roles::Column::Protected.eq(false))
        .to_owned();
    Ok(rows(db, &query, |row| column(row, 0))
        .await?
        .into_iter()
        .collect())
}

async fn may_manage(
    db: &impl ConnectionTrait,
    actor: &MemberRow,
    actor_permissions: &[String],
    role: &RoleRow,
    permissions: &[String],
) -> Result<bool, ApiError> {
    if role.protected || delegated_codes(actor_permissions, permissions).is_err() {
        return Ok(false);
    }
    let used_by_actor = team_member_roles::Entity::find()
        .filter(team_member_roles::Column::MemberId.eq(actor.id.as_str()))
        .filter(team_member_roles::Column::RoleId.eq(role.id.as_str()))
        .count(db)
        .await?
        > 0;
    Ok(!used_by_actor)
}

async fn roles(
    State(state): State<AppState>,
    session: Session,
    Query(page): Query<Page>,
    uri: Uri,
) -> Result<Response, ApiError> {
    let org = page.organization()?;
    let (number, limit, offset) = page.bounds()?;
    let account = session.account_id();
    let tx = state.db.begin().await?;
    let (actor, grants) = authorize(&tx, org, account, "team.roles.read").await?;
    let in_team = team_roles::Entity::find().filter(team_roles::Column::OrganizationId.eq(org));
    let rows = in_team
        .clone()
        .order_by_asc(team_roles::Column::Code)
        .limit(limit as u64)
        .offset(offset as u64)
        .all(&tx)
        .await?;
    let total = in_team.count(&tx).await?;
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        let permissions = role_codes(&tx, &row.id).await?;
        let can_manage = (allows(&grants, "team.roles.permissions.update")
            || allows(&grants, "team.roles.delete"))
            && may_manage(&tx, &actor, &grants, &row, &permissions).await?;
        let RoleRow {
            id,
            code,
            name,
            protected,
            version,
            ..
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
    Ok(crate::page(
        &uri,
        number,
        limit,
        page_total(total)?,
        entries,
    ))
}

async fn create_role(
    State(state): State<AppState>,
    session: Session,
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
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
    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let (_, grants) = authorize(&tx, org, account, "team.roles.create").await?;
    if !command.codes.is_empty() && !allows(&grants, "team.roles.permissions.update") {
        return Err(ApiError::Forbidden);
    }
    let permissions = delegated_codes(&grants, &command.codes)?;
    let count = team_roles::Entity::find()
        .filter(team_roles::Column::OrganizationId.eq(org.as_str()))
        .count(&tx)
        .await?;
    if count >= ROLES_LIMIT {
        return Err(ApiError::Conflict);
    }
    insert_role(&tx, org, role_code, name, false, &permissions).await?;
    tx.commit().await?;
    Ok(crate::no_content())
}

async fn update_role(
    State(state): State<AppState>,
    session: Session,
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
    let name = display_name(&command.name, 60)?;
    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let (actor, grants) = authorize(&tx, org, account, "team.roles.permissions.update").await?;
    let role = role_target(&tx, org, &command.role_id).await?;
    let current = role_codes(&tx, &role.id).await?;
    if !may_manage(&tx, &actor, &grants, &role, &current).await? {
        return Err(ApiError::Forbidden);
    }
    version(command.version, role.version)?;
    let permissions = delegated_codes(&grants, &command.codes)?;
    team_role_permissions::Entity::delete_many()
        .filter(team_role_permissions::Column::RoleId.eq(role.id.as_str()))
        .exec(&tx)
        .await?;
    insert_permissions(&tx, &role.id, &permissions).await?;
    team_roles::Entity::update_many()
        .col_expr(team_roles::Column::Name, Expr::value(name))
        .col_expr(
            team_roles::Column::Version,
            next_version(team_roles::Column::Version),
        )
        .filter(team_roles::Column::Id.eq(role.id.as_str()))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(crate::no_content())
}

async fn delete_role(
    State(state): State<AppState>,
    session: Session,
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let (actor, grants) = authorize(&tx, org, account, "team.roles.delete").await?;
    let role = role_target(&tx, org, &command.role_id).await?;
    let permissions = role_codes(&tx, &role.id).await?;
    if !may_manage(&tx, &actor, &grants, &role, &permissions).await? {
        return Err(ApiError::Forbidden);
    }
    version(command.version, role.version)?;
    // Role deletion revokes bound grants and advances affected member versions together.
    team_members::Entity::update_many()
        .col_expr(
            team_members::Column::Version,
            next_version(team_members::Column::Version),
        )
        .filter(
            team_members::Column::Id.in_subquery(
                Sql::select()
                    .column(team_member_roles::Column::MemberId)
                    .from(team_member_roles::Entity)
                    .and_where(team_member_roles::Column::RoleId.eq(role.id.as_str()))
                    .to_owned(),
            ),
        )
        .exec(&tx)
        .await?;
    team_roles::Entity::delete_by_id(role.id).exec(&tx).await?;
    tx.commit().await?;
    Ok(crate::no_content())
}

async fn assign_roles(
    State(state): State<AppState>,
    session: Session,
    Json(command): Json<Command>,
) -> Result<Response, ApiError> {
    let count = command.role_ids.len();
    if count > ROLES_LIMIT as usize {
        return Err(ApiError::BadRequest);
    }
    let requests: BTreeSet<_> = command.role_ids.into_iter().collect();
    if requests.len() != count {
        return Err(ApiError::BadRequest);
    }
    let tx = begin_write(&state, &session).await?;
    let account = session.account_id();
    let org = &command.organization_id;
    let (actor, grants) = authorize(&tx, org, account, "team.members.roles.assign").await?;
    let member = member_target(&tx, org, &command.member_id).await?;
    if member.owner || member.id == actor.id {
        return Err(ApiError::Forbidden);
    }
    version(command.version, member.version)?;
    let mut requested = BTreeSet::new();
    for request in requests {
        let role = role_target(&tx, org, &request).await?;
        if role.code == "member" {
            continue;
        }
        if role.protected {
            return Err(ApiError::Forbidden);
        }
        requested.insert(request);
    }
    let previous = custom_member_roles(&tx, &member.id).await?;
    for role in previous.symmetric_difference(&requested) {
        let permissions = role_codes(&tx, role).await?;
        delegated_codes(&grants, &permissions)?;
    }
    for role in previous.difference(&requested) {
        team_member_roles::Entity::delete_by_id((member.id.clone(), role.clone()))
            .exec(&tx)
            .await?;
    }
    for role in requested.difference(&previous) {
        attach_role(&tx, org, &member.id, role).await?;
    }
    team_members::Entity::update_many()
        .col_expr(
            team_members::Column::Version,
            next_version(team_members::Column::Version),
        )
        .filter(team_members::Column::Id.eq(member.id))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(crate::no_content())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ownership_alone_does_not_grant_permissions_or_allow_foreign_roles() {
        let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
        options.max_connections(1).sqlx_logging(false);
        let db = sea_orm::Database::connect(options)
            .await
            .expect("open isolated team database");
        crate::migrate(&db).await.expect("migrate team fixtures");
        let tx = db.begin().await.expect("begin fixture transaction");
        for name in ["alpha", "beta"] {
            accounts::Entity::insert(accounts::ActiveModel {
                id: Set(name.to_owned()),
                username: Set(name.to_owned()),
                email: Set(format!("{name}@example.invalid")),
                display_name: Set(name.to_owned()),
                password_hash: Set("fixture".to_owned()),
                ..Default::default()
            })
            .exec_without_returning(&tx)
            .await
            .expect("create fixture account");
            create_personal_team(&tx, name, name)
                .await
                .expect("create fixture team");
        }
        let org = personal_id(&tx, "alpha").await;
        let other_org = personal_id(&tx, "beta").await;

        let (owner, _) = authorize(&tx, &org, "alpha", "team.members.read")
            .await
            .expect("owner role grants member reads");
        let foreign_role = team_roles::Entity::find()
            .filter(team_roles::Column::OrganizationId.eq(other_org))
            .filter(team_roles::Column::Code.eq("owner"))
            .one(&tx)
            .await
            .expect("fetch another team's owner role")
            .expect("the other team has an owner role")
            .id;
        assert!(
            attach_role(&tx, &org, &owner.id, &foreign_role)
                .await
                .is_err()
        );

        team_member_roles::Entity::delete_many()
            .filter(team_member_roles::Column::MemberId.eq(owner.id))
            .exec(&tx)
            .await
            .expect("remove owner's role for the fixture");
        assert_eq!(
            authorize(&tx, &org, "alpha", "team.members.read")
                .await
                .unwrap_err(),
            ApiError::Forbidden,
            "ownership metadata cannot bypass a missing role grant"
        );
    }

    async fn personal_id(db: &impl ConnectionTrait, owner: &str) -> String {
        organizations::Entity::find()
            .filter(organizations::Column::OwnerId.eq(owner))
            .one(db)
            .await
            .expect("find fixture organization")
            .expect("the fixture owns a team")
            .id
    }
}
